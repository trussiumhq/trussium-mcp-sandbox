from __future__ import annotations

import base64
import hashlib
import hmac
import time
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


def test_valid_permit_single_use_and_rejects_replay() -> None:
    verifier = ApprovalVerifier(SECRET, "node-a")
    token = permit(SECRET)
    assert verifier.verify(token, "browser_click", {"selector": "#ok"}, run_id="run-1") is None
    assert (
        verifier.verify(token, "browser_click", {"selector": "#ok"}, run_id="run-1")
        == "approval permit already used"
    )


@pytest.mark.parametrize("header", [None, "bad", "v1.abc.def"])
def test_missing_or_invalid_signature_fails_closed(header: str | None) -> None:
    assert ApprovalVerifier(SECRET, "node-a").verify(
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
    kwargs: dict[str, Any], tool: str, args: dict[str, Any]
) -> None:
    token = permit(SECRET, **kwargs)
    assert ApprovalVerifier(SECRET, "node-a").verify(token, tool, args, run_id="run-1")


def test_expired_permit_rejected() -> None:
    token = permit(SECRET, issued=int(time.time()) - 100, expires=int(time.time()) - 1)
    assert ApprovalVerifier(SECRET, "node-a").verify(
        token, "browser_click", {"selector": "#ok"}, run_id="run-1"
    )


def test_permit_must_match_request_run_id() -> None:
    token = permit(SECRET)
    assert (
        ApprovalVerifier(SECRET, "node-a").verify(
            token, "browser_click", {"selector": "#ok"}, run_id="run-2"
        )
        == "approval permit target mismatch"
    )
