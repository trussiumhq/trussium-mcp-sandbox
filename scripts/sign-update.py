#!/usr/bin/env python3
"""Create the signed updater envelope and raw public-key file for one binary."""
from __future__ import annotations

import argparse
import base64
import hashlib
import json
import os
from pathlib import Path

from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--artifact", required=True, type=Path)
    parser.add_argument("--version", required=True)
    parser.add_argument("--target", required=True)
    parser.add_argument("--artifact-name")
    parser.add_argument("--manifest", required=True, type=Path)
    parser.add_argument("--public-key", required=True, type=Path)
    args = parser.parse_args()
    pem = os.environ.get("TRUSSIUM_UPDATE_SIGNING_KEY_PEM", "")
    if not pem.strip():
        raise SystemExit("TRUSSIUM_UPDATE_SIGNING_KEY_PEM is required; no update manifest was created")
    key = serialization.load_pem_private_key(pem.encode(), password=None)
    if not isinstance(key, Ed25519PrivateKey):
        raise SystemExit("TRUSSIUM_UPDATE_SIGNING_KEY_PEM must contain an Ed25519 private key")
    data = args.artifact.read_bytes()
    if not data:
        raise SystemExit("update executable is empty")
    body = json.dumps({
        "schema": 1,
        "version": args.version.removeprefix("v"),
        "target": args.target,
        "artifact_name": args.artifact_name or args.artifact.name,
        "sha256": hashlib.sha256(data).hexdigest(),
        "size": len(data),
    }, separators=(",", ":"), ensure_ascii=True)
    signature = key.sign(body.encode())
    envelope = {"manifest": body, "signature": base64.urlsafe_b64encode(signature).decode().rstrip("=")}
    args.manifest.write_text(json.dumps(envelope, separators=(",", ":")) + "\n", encoding="utf-8")
    public_key = key.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw)
    args.public_key.write_text(base64.urlsafe_b64encode(public_key).decode().rstrip("=") + "\n", encoding="ascii")


if __name__ == "__main__":
    main()
