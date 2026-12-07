"""Shared packaging and verification helpers for Clarora GPUI release scripts."""

import hashlib
from pathlib import Path


def sha256_file(path: Path) -> str:
    """Stream-hash a file in 1 MiB chunks and return its lowercase hex SHA-256."""
    digest = hashlib.sha256()
    with Path(path).open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()
