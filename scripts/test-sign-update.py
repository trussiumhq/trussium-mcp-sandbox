#!/usr/bin/env python3
"""Exercise the release signer without writing a private key to disk."""
from __future__ import annotations

import base64
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

from cryptography.hazmat.primitives import serialization
from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey


def main() -> None:
    repo = Path(__file__).resolve().parents[1]
    private = Ed25519PrivateKey.generate()
    pem = private.private_bytes(
        serialization.Encoding.PEM,
        serialization.PrivateFormat.PKCS8,
        serialization.NoEncryption(),
    ).decode()
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp)
        artifact = root / "worker"
        manifest_path = root / "manifest.json"
        public_path = root / "public.txt"
        artifact_bytes = b"fixture release executable\x00\x01"
        artifact.write_bytes(artifact_bytes)
        env = dict(os.environ, TRUSSIUM_UPDATE_SIGNING_KEY_PEM=pem)
        subprocess.run(
            [sys.executable, str(repo / "scripts/sign-update.py"), "--artifact", str(artifact),
             "--version", "v1.2.3", "--target", "linux-x86_64", "--manifest", str(manifest_path),
             "--public-key", str(public_path)],
            check=True,
            env=env,
        )
        envelope_bytes = manifest_path.read_bytes().rstrip(b"\n")
        envelope = json.loads(envelope_bytes)
        body = envelope["manifest"].encode()
        signature = base64.urlsafe_b64decode(envelope["signature"] + "==")
        public_raw = base64.urlsafe_b64decode(public_path.read_text().strip() + "=")
        assert public_raw == private.public_key().public_bytes(
            serialization.Encoding.Raw, serialization.PublicFormat.Raw
        )
        private.public_key().verify(signature, body)
        manifest = json.loads(body)
        assert manifest == {
            "schema": 1,
            "version": "1.2.3",
            "target": "linux-x86_64",
            "artifact_name": "worker",
            "sha256": __import__("hashlib").sha256(artifact_bytes).hexdigest(),
            "size": len(artifact_bytes),
        }
        # The signature covers the exact body bytes, not a reserialized JSON object.
        try:
            private.public_key().verify(signature, body + b" ")
        except InvalidSignature:
            pass
        else:
            raise AssertionError("signature unexpectedly accepted modified manifest bytes")
    print("Signed manifest and tamper rejection verified")


if __name__ == "__main__":
    main()
