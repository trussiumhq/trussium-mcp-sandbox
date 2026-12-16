"""Single-use signed approval permits for fleet MCP side effects."""

from __future__ import annotations

import base64
import hashlib
import hmac
import json
import secrets
import threading
import time
from typing import Any


def canonical_json(value: Any) -> bytes:
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode()


def arguments_digest(arguments: dict[str, Any]) -> str:
    return hashlib.sha256(canonical_json(arguments)).hexdigest()


class ApprovalVerifier:
    def __init__(self, secret: str, node_id: str, *, ttl_seconds: int = 60) -> None:
        if len(secret.encode()) < 32:
            raise ValueError("fleet approval secret must be at least 32 bytes")
        self.secret = secret.encode()
        self.node_id = node_id
        self.ttl_seconds = ttl_seconds
        self._nonces: dict[str, int] = {}
        self._lock = threading.Lock()

    def verify(
        self,
        header: str | None,
        tool: str,
        arguments: dict[str, Any],
        *,
        run_id: str | None,
    ) -> str | None:
        if not header:
            return "approval permit required"
        try:
            version, encoded, signature = header.split(".")
            if version != "v1":
                return "invalid approval permit"
            expected = hmac.new(self.secret, f"v1.{encoded}".encode(), hashlib.sha256).digest()
            provided = base64.urlsafe_b64decode(signature + "=" * (-len(signature) % 4))
            if not hmac.compare_digest(expected, provided):
                return "invalid approval permit"
            payload_raw = base64.urlsafe_b64decode(encoded + "=" * (-len(encoded) % 4))
            payload = json.loads(payload_raw)
            if canonical_json(payload) != payload_raw:
                return "invalid approval permit"
            now = int(time.time())
            issued, expires = payload["issued_at"], payload["expires_at"]
            if (
                payload["node_id"] != self.node_id
                or payload["tool"] != tool
                or not isinstance(payload.get("run_id"), str)
                or not payload["run_id"]
                or payload["run_id"] != run_id
            ):
                return "approval permit target mismatch"
            if payload["arguments_sha256"] != arguments_digest(arguments):
                return "approval permit arguments mismatch"
            if (
                not isinstance(issued, int)
                or not isinstance(expires, int)
                or issued > now + 5
                or expires <= now
                or expires <= issued
                or expires - issued > self.ttl_seconds
            ):
                return "approval permit expired or invalid"
            nonce = payload["nonce"]
            if not isinstance(nonce, str) or not nonce or len(nonce) > 128:
                return "invalid approval permit"
            with self._lock:
                self._nonces = {key: expiry for key, expiry in self._nonces.items() if expiry > now}
                if nonce in self._nonces:
                    return "approval permit already used"
                self._nonces[nonce] = expires
            return None
        except (ValueError, TypeError, KeyError, json.JSONDecodeError):
            return "invalid approval permit"


def make_test_permit(
    secret: str, node_id: str, tool: str, arguments: dict[str, Any], *, run_id: str | None = "test"
) -> str:
    now = int(time.time())
    payload = {
        "node_id": node_id,
        "run_id": run_id,
        "tool": tool,
        "arguments_sha256": arguments_digest(arguments),
        "issued_at": now,
        "expires_at": now + 30,
        "nonce": secrets.token_urlsafe(18),
    }
    encoded = base64.urlsafe_b64encode(canonical_json(payload)).decode().rstrip("=")
    signature = hmac.new(secret.encode(), f"v1.{encoded}".encode(), hashlib.sha256).digest()
    return f"v1.{encoded}.{base64.urlsafe_b64encode(signature).decode().rstrip('=')}"
