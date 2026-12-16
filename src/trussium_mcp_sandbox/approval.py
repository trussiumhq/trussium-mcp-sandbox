"""Single-use signed approval permits for fleet MCP side effects."""

from __future__ import annotations

import base64
import hashlib
import hmac
import json
import secrets
import sqlite3
import time
from contextlib import closing
from pathlib import Path
from typing import Any


def canonical_json(value: Any) -> bytes:
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode()


def arguments_digest(arguments: dict[str, Any]) -> str:
    return hashlib.sha256(canonical_json(arguments)).hexdigest()


class ApprovalVerifier:
    def __init__(
        self,
        secret: str,
        node_id: str,
        *,
        ttl_seconds: int = 60,
        state_path: Path | str | None = None,
    ) -> None:
        if len(secret.encode()) < 32:
            raise ValueError("fleet approval secret must be at least 32 bytes")
        self.secret = secret.encode()
        self.node_id = node_id
        self.ttl_seconds = ttl_seconds
        self.state_path = (
            Path(state_path)
            if state_path
            else (
                Path.home()
                / ".local"
                / "share"
                / "trussium-mcp-sandbox"
                / "approval-nonces.sqlite3"
            )
        )
        self.state_path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        self._initialize_store()

    def _connect(self) -> sqlite3.Connection:
        connection = sqlite3.connect(self.state_path, timeout=5, isolation_level=None)
        connection.execute("PRAGMA busy_timeout = 5000")
        return connection

    def _initialize_store(self) -> None:
        with closing(self._connect()) as connection:
            connection.execute(
                "CREATE TABLE IF NOT EXISTS used_approval_nonces ("
                "nonce TEXT PRIMARY KEY, expires_at INTEGER NOT NULL)"
            )
        self.state_path.chmod(0o600)

    def _consume_nonce(self, nonce: str, expires_at: int, now: int) -> bool:
        """Atomically consume a nonce across processes and restarts."""
        with closing(self._connect()) as connection:
            connection.execute("BEGIN IMMEDIATE")
            connection.execute("DELETE FROM used_approval_nonces WHERE expires_at <= ?", (now,))
            try:
                connection.execute(
                    "INSERT INTO used_approval_nonces (nonce, expires_at) VALUES (?, ?)",
                    (nonce, expires_at),
                )
            except sqlite3.IntegrityError:
                connection.rollback()
                return False
            connection.commit()
        return True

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
            if not self._consume_nonce(nonce, expires, now):
                return "approval permit already used"
            return None
        except (ValueError, TypeError, KeyError, json.JSONDecodeError):
            return "invalid approval permit"
        except sqlite3.Error:
            # Storage failures must fail closed; never execute a mutation if
            # single-use state could not be recorded durably.
            return "approval permit state unavailable"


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
