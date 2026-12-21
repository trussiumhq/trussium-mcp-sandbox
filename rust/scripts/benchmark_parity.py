"""Benchmark and verify contract parity between Python and Rust MCP sandboxes."""

from __future__ import annotations

import argparse
import json
import os
import socket
import subprocess
import sys
import tempfile
import time
from contextlib import ExitStack
from pathlib import Path
from typing import Any

import httpx

REPO_ROOT = Path(__file__).resolve().parents[2]
DEFAULT_ALLOWED_TOOLS = "read_file,write_file,edit_file,search_files"


def _free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def _default_rust_binary() -> Path:
    candidates = [
        REPO_ROOT / "rust" / "target" / "debug" / "trussium-mcp-sandbox-rs",
        REPO_ROOT / "rust" / "target" / "release" / "trussium-mcp-sandbox-rs",
    ]
    if sys.platform == "win32":
        candidates = [path.with_suffix(".exe") for path in candidates]
    for candidate in candidates:
        if candidate.is_file():
            return candidate
    return candidates[0]


def _rss_kib(pid: int) -> int | None:
    try:
        output = subprocess.check_output(
            ["ps", "-o", "rss=", "-p", str(pid)],
            text=True,
            stderr=subprocess.DEVNULL,
        ).strip()
    except (OSError, subprocess.SubprocessError):
        return None
    if not output:
        return None
    try:
        return int(output.splitlines()[0].strip())
    except ValueError:
        return None


def _percentile(sorted_values: list[float], pct: float) -> float:
    if not sorted_values:
        raise ValueError("Cannot compute percentile of empty list")
    if len(sorted_values) == 1:
        return sorted_values[0]
    rank = (len(sorted_values) - 1) * (pct / 100.0)
    low = int(rank)
    high = min(low + 1, len(sorted_values) - 1)
    weight = rank - low
    return sorted_values[low] * (1.0 - weight) + sorted_values[high] * weight


def _terminate_process(process: subprocess.Popen[bytes]) -> None:
    if process.poll() is not None:
        return
    process.terminate()
    try:
        process.wait(timeout=5)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait(timeout=5)


def _wait_for_health(
    endpoint: str,
    process: subprocess.Popen[bytes],
    start_time: float,
    timeout_s: float,
    label: str,
) -> float:
    deadline = start_time + timeout_s
    with httpx.Client(timeout=0.5) as client:
        while time.perf_counter() < deadline:
            if process.poll() is not None:
                stderr = ""
                if process.stderr is not None:
                    stderr = process.stderr.read().decode(errors="replace")
                raise RuntimeError(f"{label} sandbox exited early: {stderr}")
            try:
                response = client.get(f"{endpoint}/health/live")
                if response.status_code == 200:
                    payload = response.json()
                    if payload != {"status": "ok"}:
                        raise AssertionError(
                            f"{label} /health/live returned unexpected payload: {payload!r}"
                        )
                    return (time.perf_counter() - start_time) * 1000.0
            except httpx.HTTPError:
                time.sleep(0.02)
    raise RuntimeError(f"{label} sandbox did not become healthy within {timeout_s:.1f}s")


def _fetch_node_info(client: httpx.Client, endpoint: str, token: str, label: str) -> dict[str, Any]:
    unauth = client.get(f"{endpoint}/node/info")
    if unauth.status_code != 401:
        raise AssertionError(
            f"{label} /node/info without auth returned {unauth.status_code}, expected 401"
        )
    response = client.get(
        f"{endpoint}/node/info",
        headers={"Authorization": f"Bearer {token}"},
    )
    response.raise_for_status()
    data = response.json()
    if not isinstance(data, dict):
        raise TypeError(f"{label} /node/info did not return a JSON object")
    return data


def _fetch_tools_list(
    client: httpx.Client, endpoint: str, token: str, label: str, request_id: int = 1
) -> list[dict[str, Any]]:
    payload = {"jsonrpc": "2.0", "id": request_id, "method": "tools/list", "params": {}}
    if request_id == 1:
        unauth = client.post(f"{endpoint}/v1/mcp", json=payload)
        if unauth.status_code != 401:
            raise AssertionError(
                f"{label} /v1/mcp without auth returned {unauth.status_code}, expected 401"
            )
    response = client.post(
        f"{endpoint}/v1/mcp",
        json=payload,
        headers={"Authorization": f"Bearer {token}"},
    )
    response.raise_for_status()
    body = response.json()
    tools = body.get("result", {}).get("tools")
    if not isinstance(tools, list):
        raise TypeError(f"{label} tools/list returned invalid payload: {body!r}")
    return tools


def _assert_parity(
    py_info: dict[str, Any],
    rs_info: dict[str, Any],
    py_tools: list[dict[str, Any]],
    rs_tools: list[dict[str, Any]],
) -> dict[str, Any]:
    for label, info in (("python", py_info), ("rust", rs_info)):
        if "workspace_root" in info:
            raise AssertionError(f"{label} /node/info leaked workspace_root")
        if "files" not in info.get("capabilities", []):
            raise AssertionError(f"{label} /node/info missing 'files' capability: {info!r}")

    for field in ("node_id", "hostname", "os", "arch", "cpu_count", "policy", "tags"):
        if py_info.get(field) != rs_info.get(field):
            raise AssertionError(
                f"/node/info mismatch for {field!r}: python={py_info.get(field)!r} "
                f"rust={rs_info.get(field)!r}"
            )

    if sorted(py_info.get("allowed_tools", [])) != sorted(rs_info.get("allowed_tools", [])):
        raise AssertionError(
            f"/node/info allowed_tools mismatch: python={py_info.get('allowed_tools')!r} "
            f"rust={rs_info.get('allowed_tools')!r}"
        )

    py_by_name = {tool["name"]: tool for tool in py_tools}
    rs_by_name = {tool["name"]: tool for tool in rs_tools}
    expected_names = set(DEFAULT_ALLOWED_TOOLS.split(","))
    if set(py_by_name) != set(rs_by_name) or set(py_by_name) != expected_names:
        raise AssertionError(
            f"tools/list names mismatch: python={sorted(py_by_name)} "
            f"rust={sorted(rs_by_name)} expected={sorted(expected_names)}"
        )

    for name in sorted(expected_names):
        py_tool = py_by_name[name]
        rs_tool = rs_by_name[name]
        if not py_tool.get("description") or not rs_tool.get("description"):
            raise AssertionError(f"Tool {name!r} missing description in parity check")
        py_schema = py_tool.get("inputSchema", {})
        rs_schema = rs_tool.get("inputSchema", {})
        if py_schema.get("type") != "object" or rs_schema.get("type") != "object":
            raise AssertionError(f"Tool {name!r} inputSchema type must be 'object'")
        if set(py_schema.get("properties", {})) != set(rs_schema.get("properties", {})):
            raise AssertionError(
                f"Tool {name!r} properties mismatch: "
                f"python={sorted(py_schema.get('properties', {}))} "
                f"rust={sorted(rs_schema.get('properties', {}))}"
            )
        if set(py_schema.get("required", [])) != set(rs_schema.get("required", [])):
            raise AssertionError(
                f"Tool {name!r} required mismatch: "
                f"python={sorted(py_schema.get('required', []))} "
                f"rust={sorted(rs_schema.get('required', []))}"
            )

    return {
        "health_live": True,
        "node_info": True,
        "tools_list": True,
        "tool_count": len(expected_names),
        "tools": sorted(expected_names),
    }


def _benchmark_server(
    *,
    label: str,
    cmd: list[str],
    env: dict[str, str],
    port: int,
    token: str,
    requests_count: int,
    warmup_count: int,
    startup_timeout_s: float,
    binary_size_bytes: int | None,
    stack: ExitStack,
) -> tuple[dict[str, Any], dict[str, Any], list[dict[str, Any]]]:
    endpoint = f"http://127.0.0.1:{port}"
    start_time = time.perf_counter()
    process = subprocess.Popen(
        cmd,
        env=env,
        cwd=str(REPO_ROOT),
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
    )
    stack.callback(_terminate_process, process)

    startup_ms = _wait_for_health(endpoint, process, start_time, startup_timeout_s, label)

    with httpx.Client(timeout=5.0) as client:
        node_info = _fetch_node_info(client, endpoint, token, label)
        tools = _fetch_tools_list(client, endpoint, token, label, request_id=1)

        for idx in range(warmup_count):
            _fetch_tools_list(client, endpoint, token, label, request_id=100 + idx)

        latencies_ms: list[float] = []
        for idx in range(requests_count):
            t0 = time.perf_counter()
            _fetch_tools_list(client, endpoint, token, label, request_id=1000 + idx)
            latencies_ms.append((time.perf_counter() - t0) * 1000.0)

    rss_kib = _rss_kib(process.pid)
    sorted_latencies = sorted(latencies_ms)
    metrics: dict[str, Any] = {
        "startup_ms": round(startup_ms, 2),
        "tools_list_p50_ms": round(_percentile(sorted_latencies, 50.0), 3),
        "tools_list_p95_ms": round(_percentile(sorted_latencies, 95.0), 3),
        "tools_list_mean_ms": round(sum(sorted_latencies) / len(sorted_latencies), 3),
        "rss_kib": rss_kib,
        "rss_mib": round(rss_kib / 1024.0, 2) if rss_kib is not None else None,
        "binary_size_bytes": binary_size_bytes,
        "binary_size_mib": (
            round(binary_size_bytes / (1024.0 * 1024.0), 2)
            if binary_size_bytes is not None
            else None
        ),
    }
    return metrics, node_info, tools


def _format_markdown(summary: dict[str, Any]) -> str:
    py = summary["python"]
    rs = summary["rust"]

    def _fmt(value: Any, suffix: str = "") -> str:
        return f"{value}{suffix}" if value is not None else "n/a"

    lines = [
        "### Rust vs Python Sandbox Parity & Benchmark Summary",
        "",
        "| Metric | Python (`trussium_mcp_sandbox.app`) | Rust (`trussium-mcp-sandbox-rs`) |",
        "| --- | ---: | ---: |",
        f"| Startup to `/health/live` | {_fmt(py['startup_ms'], ' ms')} | {_fmt(rs['startup_ms'], ' ms')} |",
        f"| `tools/list` p50 ({summary['requests']} reqs) | {_fmt(py['tools_list_p50_ms'], ' ms')} | {_fmt(rs['tools_list_p50_ms'], ' ms')} |",
        f"| `tools/list` p95 ({summary['requests']} reqs) | {_fmt(py['tools_list_p95_ms'], ' ms')} | {_fmt(rs['tools_list_p95_ms'], ' ms')} |",
        f"| Process RSS | {_fmt(py['rss_mib'], ' MiB')} | {_fmt(rs['rss_mib'], ' MiB')} |",
        f"| Binary size | {_fmt(py['binary_size_mib'], ' MiB')} | {_fmt(rs['binary_size_mib'], ' MiB')} |",
        "",
        (
            f"Parity checks: `/health/live`={summary['parity']['health_live']}, "
            f"`/node/info`={summary['parity']['node_info']}, "
            f"`tools/list`={summary['parity']['tools_list']} "
            f"({summary['parity']['tool_count']} tools)."
        ),
    ]
    return "\n".join(lines)


def run_benchmark(
    *,
    rust_binary: Path,
    requests_count: int = 100,
    warmup_count: int = 5,
    startup_timeout_s: float = 15.0,
) -> dict[str, Any]:
    resolved_rust = rust_binary.resolve()
    if not resolved_rust.is_file():
        raise FileNotFoundError(
            f"Rust sandbox binary not found at {resolved_rust}. "
            "Build it with: cargo build --manifest-path rust/Cargo.toml --locked"
        )

    token = "parity-benchmark-token"
    with tempfile.TemporaryDirectory(prefix="trussium-parity-bench-") as temp:
        root = Path(temp)
        (root / "fixture.txt").write_text("trussium parity benchmark\n", encoding="utf-8")

        base_env = {
            **os.environ,
            "HOST": "127.0.0.1",
            "WORKSPACE_ROOT": str(root),
            "MCP_SANDBOX_TOKEN": token,
            "SANDBOX_NODE_ID": "parity-bench-node",
            "SANDBOX_ALLOWED_TOOLS": DEFAULT_ALLOWED_TOOLS,
            "SANDBOX_NODE_POLICY": "ask-first",
            "SANDBOX_NODE_TAGS": "parity,benchmark",
            "SANDBOX_MDNS_ENABLED": "false",
        }

        py_port = _free_port()
        rs_port = _free_port()
        while rs_port == py_port:
            rs_port = _free_port()

        with ExitStack() as stack:
            py_metrics, py_info, py_tools = _benchmark_server(
                label="python",
                cmd=[sys.executable, "-c", "from trussium_mcp_sandbox.app import main; main()"],
                env={**base_env, "PORT": str(py_port)},
                port=py_port,
                token=token,
                requests_count=requests_count,
                warmup_count=warmup_count,
                startup_timeout_s=startup_timeout_s,
                binary_size_bytes=None,
                stack=stack,
            )
            rs_metrics, rs_info, rs_tools = _benchmark_server(
                label="rust",
                cmd=[str(resolved_rust)],
                env={**base_env, "PORT": str(rs_port)},
                port=rs_port,
                token=token,
                requests_count=requests_count,
                warmup_count=warmup_count,
                startup_timeout_s=startup_timeout_s,
                binary_size_bytes=resolved_rust.stat().st_size,
                stack=stack,
            )

    parity = _assert_parity(py_info, rs_info, py_tools, rs_tools)
    return {
        "requests": requests_count,
        "warmup": warmup_count,
        "rust_binary": str(resolved_rust),
        "parity": parity,
        "python": py_metrics,
        "rust": rs_metrics,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Benchmark and verify contract parity between Python and Rust sandboxes."
    )
    parser.add_argument(
        "binary_pos",
        nargs="?",
        help="Optional path to compiled trussium-mcp-sandbox-rs binary.",
    )
    parser.add_argument(
        "--rust-binary",
        dest="rust_binary",
        help="Path to compiled trussium-mcp-sandbox-rs binary.",
    )
    parser.add_argument(
        "-n",
        "--requests",
        type=int,
        default=100,
        help="Number of sequential tools/list requests per server (default: 100).",
    )
    parser.add_argument(
        "--warmup",
        type=int,
        default=5,
        help="Number of warmup tools/list requests per server (default: 5).",
    )
    parser.add_argument(
        "--timeout",
        type=float,
        default=15.0,
        help="Startup timeout in seconds waiting for /health/live (default: 15.0).",
    )
    parser.add_argument(
        "--json-out",
        type=Path,
        default=None,
        help="Optional path to write the JSON benchmark summary.",
    )
    args = parser.parse_args(argv)

    rust_bin_arg = args.rust_binary or args.binary_pos
    rust_binary = Path(rust_bin_arg) if rust_bin_arg else _default_rust_binary()

    summary = run_benchmark(
        rust_binary=rust_binary,
        requests_count=args.requests,
        warmup_count=args.warmup,
        startup_timeout_s=args.timeout,
    )

    if args.json_out is not None:
        args.json_out.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")

    print(_format_markdown(summary))
    print()
    print(json.dumps(summary, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
