from __future__ import annotations

import base64
import hashlib
import hmac
import sqlite3
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any

import pytest

from trussium_mcp_sandbox.approval import ApprovalVerifier, arguments_digest, canonical_json

SECRET = "s" * 32


def test_weak_secret_is_rejected() -> None:
    with pytest.raises(ValueError, match="at least 32 bytes"):
        ApprovalVerifier("too-short", "node-a")


def permit(
    secret: str,
    *,
    node: str = "node-a",
    tool: str = "browser_click",
    args: dict[str, Any] | None = None,
    issued: int | None = None,
    expires: int | None = None,
    nonce: str = "nonce",
) -> str:
    issued = int(time.time()) if issued is None else issued
    payload = {
        "node_id": node,
        "run_id": "run-1",
        "tool": tool,
        "arguments_sha256": arguments_digest(args or {"selector": "#ok"}),
        "issued_at": issued,
        "expires_at": expires or issued + 30,
        "nonce": nonce,
    }
    encoded = base64.urlsafe_b64encode(canonical_json(payload)).decode().rstrip("=")
    sig = hmac.new(secret.encode(), f"v1.{encoded}".encode(), hashlib.sha256).digest()
    return f"v1.{encoded}.{base64.urlsafe_b64encode(sig).decode().rstrip('=')}"


def test_valid_permit_single_use_and_rejects_replay(tmp_path: Path) -> None:
    state_path = tmp_path / "approval.sqlite3"
    verifier = ApprovalVerifier(SECRET, "node-a", state_path=state_path)
    token = permit(SECRET)
    assert verifier.verify(token, "browser_click", {"selector": "#ok"}, run_id="run-1") is None
    assert (
        verifier.verify(token, "browser_click", {"selector": "#ok"}, run_id="run-1")
        == "approval permit already used"
    )


def test_used_permit_stays_rejected_after_verifier_restart(tmp_path: Path) -> None:
    state_path = tmp_path / "approval.sqlite3"
    token = permit(SECRET)
    first = ApprovalVerifier(SECRET, "node-a", state_path=state_path)
    assert first.verify(token, "browser_click", {"selector": "#ok"}, run_id="run-1") is None

    restarted = ApprovalVerifier(SECRET, "node-a", state_path=state_path)
    assert (
        restarted.verify(token, "browser_click", {"selector": "#ok"}, run_id="run-1")
        == "approval permit already used"
    )


def test_used_permit_is_shared_across_verifier_instances(tmp_path: Path) -> None:
    state_path = tmp_path / "approval.sqlite3"
    token = permit(SECRET)
    first = ApprovalVerifier(SECRET, "node-a", state_path=state_path)
    second = ApprovalVerifier(SECRET, "node-a", state_path=state_path)
    assert first.verify(token, "browser_click", {"selector": "#ok"}, run_id="run-1") is None
    assert (
        second.verify(token, "browser_click", {"selector": "#ok"}, run_id="run-1")
        == "approval permit already used"
    )


def test_concurrent_requests_can_consume_permit_only_once(tmp_path: Path) -> None:
    state_path = tmp_path / "approval.sqlite3"
    verifiers = [ApprovalVerifier(SECRET, "node-a", state_path=state_path) for _ in range(2)]
    token = permit(SECRET)
    with ThreadPoolExecutor(max_workers=2) as executor:
        results = list(
            executor.map(
                lambda verifier: verifier.verify(
                    token, "browser_click", {"selector": "#ok"}, run_id="run-1"
                ),
                verifiers,
            )
        )
    assert results.count(None) == 1
    assert results.count("approval permit already used") == 1


def test_store_failure_fails_closed(tmp_path: Path) -> None:
    blocker = tmp_path / "not-a-directory"
    blocker.write_text("x")
    with pytest.raises((OSError, sqlite3.Error)):
        ApprovalVerifier(SECRET, "node-a", state_path=blocker / "approval.sqlite3")


@pytest.mark.parametrize("header", [None, "bad", "v1.abc.def"])
def test_missing_or_invalid_signature_fails_closed(header: str | None, tmp_path: Path) -> None:
    assert ApprovalVerifier(SECRET, "node-a", state_path=tmp_path / "approval.sqlite3").verify(
        header, "browser_click", {"selector": "#ok"}, run_id="run-1"
    )


@pytest.mark.parametrize(
    "kwargs,tool,args",
    [
        ({"node": "node-b"}, "browser_click", {"selector": "#ok"}),
        ({}, "browser_type", {"selector": "#ok"}),
        ({}, "browser_click", {"selector": "#no"}),
    ],
)
def test_permit_is_bound_to_node_tool_and_arguments(
    kwargs: dict[str, Any], tool: str, args: dict[str, Any], tmp_path: Path
) -> None:
    token = permit(SECRET, **kwargs)
    assert ApprovalVerifier(SECRET, "node-a", state_path=tmp_path / "approval.sqlite3").verify(
        token, tool, args, run_id="run-1"
    )


def test_expired_permit_rejected(tmp_path: Path) -> None:
    token = permit(SECRET, issued=int(time.time()) - 100, expires=int(time.time()) - 1)
    assert ApprovalVerifier(SECRET, "node-a", state_path=tmp_path / "approval.sqlite3").verify(
        token, "browser_click", {"selector": "#ok"}, run_id="run-1"
    )


def test_permit_must_match_request_run_id(tmp_path: Path) -> None:
    token = permit(SECRET)
    assert (
        ApprovalVerifier(SECRET, "node-a", state_path=tmp_path / "approval.sqlite3").verify(
            token, "browser_click", {"selector": "#ok"}, run_id="run-2"
        )
        == "approval permit target mismatch"
    )
