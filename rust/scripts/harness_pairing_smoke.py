"""Exercise one-time Harness pairing against a real Rust HTTPS Sandbox.

The smoke test creates a temporary test CA, explicitly trusts it through
SSL_CERT_FILE, and maps a .local test name to loopback. Production certificate
verification and hostname checking stay enabled.
"""

from __future__ import annotations

import os
import re
import socket
import asyncio
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import Any

HARNESS_SRC = os.environ.get("TRUSSIUM_HARNESS_SRC")
if HARNESS_SRC:
    sys.path.insert(0, HARNESS_SRC)


def _run(*args: str) -> None:
    subprocess.run(args, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)


def _make_certificates(root: Path) -> tuple[Path, Path, Path]:
    ca_key = root / "test-ca.key"
    ca_cert = root / "test-ca.pem"
    server_key = root / "sandbox.key"
    server_csr = root / "sandbox.csr"
    server_cert = root / "sandbox.pem"
    ext = root / "server.ext"
    _run(
        "openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
        "-keyout", str(ca_key), "-out", str(ca_cert), "-days", "1",
        "-subj", "/CN=Trussium pairing test CA",
    )
    _run(
        "openssl", "req", "-new", "-newkey", "rsa:2048", "-nodes",
        "-keyout", str(server_key), "-out", str(server_csr),
        "-subj", "/CN=worker-pairing.local",
    )
    ext.write_text(
        "subjectAltName=DNS:worker-pairing.local\n"
        "extendedKeyUsage=serverAuth\n"
        "basicConstraints=CA:FALSE\n"
        "keyUsage=digitalSignature,keyEncipherment\n",
        encoding="ascii",
    )
    _run(
        "openssl", "x509", "-req", "-in", str(server_csr),
        "-CA", str(ca_cert), "-CAkey", str(ca_key), "-CAcreateserial",
        "-out", str(server_cert), "-days", "1", "-extfile", str(ext),
    )
    return ca_cert, server_cert, server_key


def _free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def _pair_code(binary: str, env: dict[str, str]) -> str:
    output = subprocess.check_output([binary, "pair-code"], env=env, text=True)
    match = re.search(r"\b([0-9A-HJKMNP-TV-Z]{4}(?:-[0-9A-HJKMNP-TV-Z]{4}){3})\b", output)
    if not match:
        raise AssertionError("Sandbox pair-code CLI did not print the expected one-time code")
    return match.group(1)


def main() -> int:
    if len(sys.argv) != 2:
        raise SystemExit("usage: harness_pairing_smoke.py PATH_TO_RUST_BINARY")
    binary = str(Path(sys.argv[1]).resolve())
    host = "worker-pairing.local"
    node_id = "worker-pairing-smoke"
    token = "rust-pairing-smoke-token-" + "t" * 32
    approval = "rust-pairing-smoke-approval-" + "a" * 32

    with tempfile.TemporaryDirectory(prefix="trussium-pairing-smoke-") as temp:
        root = Path(temp)
        workspace = root / "workspace"
        workspace.mkdir()
        ca_cert, server_cert, server_key = _make_certificates(root)
        # Generate a distinct root to prove that Harness verification rejects
        # the server when the configured trust store is unrelated.
        wrong_root = root / "wrong-root"
        wrong_root.mkdir()
        wrong_ca_cert = wrong_root / "wrong-ca.pem"
        _run(
            "openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
            "-keyout", str(wrong_root / "wrong-ca.key"), "-out", str(wrong_ca_cert),
            "-days", "1", "-subj", "/CN=Untrusted pairing test CA",
        )

        port = _free_port()
        pairing_state = root / "pairing-state.json"
        env = {
            **os.environ,
            # Bind the listener on all local interfaces. The test client maps
            # the synthetic .local endpoint to loopback below; binding only to
            # 127.0.0.1 can race/fail on macOS when axum-server resolves the
            # configured host before starting its TLS listener.
            "HOST": "0.0.0.0",
            "PORT": str(port),
            "WORKSPACE_ROOT": str(workspace),
            "SANDBOX_NODE_ID": node_id,
            "SANDBOX_NODE_TOKEN": token,
            "SANDBOX_FLEET_APPROVAL_SECRET": approval,
            "SANDBOX_NODE_POLICY": "ask-first",
            "SANDBOX_ALLOWED_TOOLS": "get_workspace_info,read_file,search_files",
            "SANDBOX_MDNS_ENABLED": "false",
            "SANDBOX_MDNS_HOSTNAME": host,
            "SANDBOX_PAIRING_STATE_PATH": str(pairing_state),
            "SANDBOX_TLS_CERTFILE": str(server_cert),
            "SANDBOX_TLS_KEYFILE": str(server_key),
            "NO_PROXY": f"{host},localhost,127.0.0.1",
            "no_proxy": f"{host},localhost,127.0.0.1",
        }
        process = subprocess.Popen(
            [binary], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE
        )
        real_getaddrinfo = socket.getaddrinfo
        real_loop_getaddrinfo = asyncio.BaseEventLoop.getaddrinfo

        def _loopback_alias(name: Any) -> Any:
            # Resolver callers may pass an IDNA byte string or an absolute
            # DNS name with its trailing root dot. Match both forms exactly,
            # while leaving every other name untouched.
            normalized = name.decode("ascii") if isinstance(name, bytes) else name
            if isinstance(normalized, str) and normalized.rstrip(".").lower() == host:
                return "127.0.0.1"
            return name

        def resolve_test_node(name: Any, service: Any, *args: Any, **kwargs: Any) -> Any:
            name = _loopback_alias(name)
            return real_getaddrinfo(name, service, *args, **kwargs)

        async def resolve_loop_test_node(
            loop: asyncio.BaseEventLoop, name: Any, service: Any, *args: Any, **kwargs: Any
        ) -> Any:
            name = _loopback_alias(name)
            return await real_loop_getaddrinfo(loop, name, service, *args, **kwargs)

        try:
            socket.getaddrinfo = resolve_test_node  # type: ignore[assignment]
            asyncio.BaseEventLoop.getaddrinfo = resolve_loop_test_node  # type: ignore[method-assign]
            os.environ["TRUSSIUM_HARNESS_DB"] = str(root / "harness.db")
            os.environ["TRUSSIUM_HARNESS_FLEET_FILE"] = str(root / "fleet.json")
            os.environ["NO_PROXY"] = f"{host},localhost,127.0.0.1"
            os.environ["no_proxy"] = f"{host},localhost,127.0.0.1"
            # Ensure a host-level HTTP proxy cannot intercept this local test
            # connection. The request still uses real TLS and CA verification.
            for proxy_var in ("HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"):
                os.environ.pop(proxy_var, None)
            endpoint = f"https://{host}:{port}/v1/mcp"
            pair_env = {**env, "SSL_CERT_FILE": str(ca_cert)}

            # Wait until the actual TLS server is listening and certificate
            # verification succeeds against the explicit temporary CA.
            os.environ["SSL_CERT_FILE"] = str(ca_cert)
            # Import Harness/httpx after setting the CA. Some Python/OpenSSL
            # builds cache their default trust store at import time, so
            # changing SSL_CERT_FILE between requests can make a later valid
            # request use the earlier bad CA and appear as a connect timeout.
            from fastapi.testclient import TestClient
            import httpx
            from trussium_agent_harness.server import create_app  # noqa: E402

            last_tls_error = "no request attempted"
            for _ in range(100):
                if process.poll() is not None:
                    detail = process.stderr.read().decode(errors="replace") if process.stderr else ""
                    raise RuntimeError(f"Rust Sandbox exited before TLS became ready: {detail}")
                try:
                    with httpx.Client(verify=True, timeout=0.3) as http:
                        if http.get(f"https://{host}:{port}/health/live").status_code == 200:
                            break
                except httpx.HTTPError as exc:
                    last_tls_error = f"{type(exc).__name__}: {exc}"
                    time.sleep(0.1)
            else:
                process.terminate()
                process.wait(timeout=5)
                detail = process.stderr.read().decode(errors="replace") if process.stderr else ""
                raise RuntimeError(
                    "Rust Sandbox did not become ready over verified HTTPS; "
                    f"last client error: {last_tls_error}; server stderr: {detail}"
                )

            code = _pair_code(binary, pair_env)
            payload = {
                "node_id": node_id,
                "hostname": f"{host}",
                "mcp_url": endpoint,
                "code": code,
                "tags": ["ci", "pairing"],
            }
            with TestClient(create_app()) as client:
                # Exercise normal certificate verification with an explicit
                # wrong root without mutating process-wide trust underneath
                # Harness's cached AsyncClient TLS defaults.
                try:
                    with httpx.Client(verify=str(wrong_ca_cert), timeout=1.0) as wrong_root_client:
                        wrong_root_client.get(f"https://{host}:{port}/health/live")
                except httpx.ConnectError as exc:
                    if "certificate verify failed" not in str(exc).lower():
                        raise AssertionError(
                            f"Untrusted-root connection failed for a reason other than TLS verification: {exc}"
                        ) from exc
                else:
                    raise AssertionError("Sandbox TLS unexpectedly trusted an unrelated test CA")

                invalid_code = client.post(
                    "/api/nodes/discovered/pair",
                    json={**payload, "code": "0000-0000-0000-0000"},
                )
                assert invalid_code.status_code == 401, invalid_code.text
                assert client.get("/api/nodes").json() == {"nodes": []}

                paired = client.post("/api/nodes/discovered/pair", json=payload)
                assert paired.status_code == 200, paired.text
                assert paired.json()["node"]["node_id"] == node_id
                assert paired.json()["node"]["online"] is True
                assert token not in paired.text and approval not in paired.text
                saved = client.get("/api/nodes").json()["nodes"]
                assert len(saved) == 1 and saved[0]["node_id"] == node_id
                assert "mcp_token" not in saved[0] and "approval_secret" not in saved[0]

                disconnected = client.delete(f"/api/nodes/{node_id}")
                assert disconnected.status_code == 200, disconnected.text
                assert client.get("/api/nodes").json()["nodes"] == []
                replay = client.post("/api/nodes/discovered/pair", json=payload)
                assert replay.status_code == 401, replay.text
                assert client.get("/api/nodes").json()["nodes"] == []

            print("Verified Rust HTTPS pairing, bad-CA rejection, invalid-code rejection, identity probe, redaction, and replay protection passed")
            return 0
        finally:
            socket.getaddrinfo = real_getaddrinfo  # type: ignore[assignment]
            asyncio.BaseEventLoop.getaddrinfo = real_loop_getaddrinfo  # type: ignore[method-assign]
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait(timeout=5)


if __name__ == "__main__":
    raise SystemExit(main())
