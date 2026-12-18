"""Workspace-jailed coding tools (read, edit, write, search, run_command)."""

from __future__ import annotations

import asyncio
from pathlib import Path

MAX_FILE_BYTES = 1_048_576
MAX_OUTPUT_CHARS = 32_768
MAX_SEARCH_MATCHES = 100


class WorkspaceError(Exception):
    """Raised when a workspace tool input or execution violates sandbox rules."""


class WorkspaceToolbox:
    """Bounded filesystem and command execution jailed to a root directory."""

    def __init__(self, root: Path) -> None:
        self._root = root.resolve()
        if not self._root.exists() or not self._root.is_dir():
            raise WorkspaceError(f"Workspace root does not exist: {self._root}")

    @property
    def root(self) -> Path:
        return self._root

    def get_workspace_info(self) -> dict[str, object]:
        """Return the configured workspace directory without running a shell."""
        return {"working_directory": str(self._root)}

    def resolve_path(self, relative_path: str) -> Path:
        """Resolve a relative path strictly inside the workspace root."""
        if Path(relative_path).is_absolute():
            raise WorkspaceError(
                "Absolute paths are not allowed; provide a workspace-relative path"
            )
        candidate = (self._root / relative_path).resolve()
        try:
            candidate.relative_to(self._root)
        except ValueError as exc:
            raise WorkspaceError("Path escapes workspace root") from exc
        return candidate

    def read_file(
        self,
        path: str,
        *,
        start_line: int = 1,
        end_line: int = 200,
    ) -> dict[str, object]:
        target = self.resolve_path(path)
        if not target.is_file():
            raise WorkspaceError(f"File not found: {path}")
        if target.stat().st_size > MAX_FILE_BYTES:
            raise WorkspaceError(f"File exceeds {MAX_FILE_BYTES} bytes limit")
        lines = target.read_text(encoding="utf-8").splitlines()
        start_idx = max(0, start_line - 1)
        end_idx = min(len(lines), end_line)
        return {
            "path": path,
            "start_line": start_idx + 1,
            "end_line": end_idx,
            "total_lines": len(lines),
            "content": "\n".join(lines[start_idx:end_idx]),
        }

    def write_file(
        self,
        path: str,
        content: str,
        *,
        overwrite: bool = False,
    ) -> dict[str, object]:
        target = self.resolve_path(path)
        if len(content.encode("utf-8")) > MAX_FILE_BYTES:
            raise WorkspaceError(f"Content exceeds {MAX_FILE_BYTES} bytes limit")
        if target.exists() and not overwrite:
            raise WorkspaceError(f"File already exists and overwrite=False: {path}")
        target.parent.mkdir(parents=True, exist_ok=True)
        # Re-verify parent after mkdir to prevent symlinked parent escape.
        target.parent.resolve().relative_to(self._root)
        target.write_text(content, encoding="utf-8")
        return {"path": path, "bytes_written": len(content.encode("utf-8"))}

    def edit_file(
        self,
        path: str,
        target_text: str,
        replacement: str,
    ) -> dict[str, object]:
        target = self.resolve_path(path)
        if not target.is_file():
            raise WorkspaceError(f"File not found: {path}")
        existing = target.read_text(encoding="utf-8")
        count = existing.count(target_text)
        if count == 0:
            raise WorkspaceError("Target text not found in file")
        updated = existing.replace(target_text, replacement)
        if len(updated.encode("utf-8")) > MAX_FILE_BYTES:
            raise WorkspaceError(f"Updated file exceeds {MAX_FILE_BYTES} bytes limit")
        target.write_text(updated, encoding="utf-8")
        return {"path": path, "replacements": count}

    def search_files(self, query: str, *, path: str = ".") -> dict[str, object]:
        base = self.resolve_path(path)
        if not base.exists():
            raise WorkspaceError(f"Search path not found: {path}")
        matches: list[dict[str, object]] = []
        candidates = [base] if base.is_file() else sorted(base.rglob("*"))
        for item in candidates:
            if not item.is_file():
                continue
            try:
                item.resolve().relative_to(self._root)
                if item.stat().st_size > MAX_FILE_BYTES:
                    continue
                text = item.read_text(encoding="utf-8")
            except (OSError, UnicodeDecodeError, ValueError):
                continue
            rel = str(item.relative_to(self._root))
            for idx, line in enumerate(text.splitlines(), start=1):
                if query in line:
                    matches.append({"path": rel, "line": idx, "text": line[:300]})
                    if len(matches) >= MAX_SEARCH_MATCHES:
                        return {"query": query, "matches": matches, "truncated": True}
        return {"query": query, "matches": matches, "truncated": False}

    async def run_command(
        self,
        command: str,
        *,
        timeout_seconds: int = 30,
    ) -> dict[str, object]:
        proc = await asyncio.create_subprocess_shell(
            command,
            cwd=str(self._root),
            stdout=asyncio.subprocess.PIPE,
            stderr=asyncio.subprocess.PIPE,
        )
        try:
            stdout_bytes, stderr_bytes = await asyncio.wait_for(
                proc.communicate(),
                timeout=timeout_seconds,
            )
        except TimeoutError as exc:
            proc.kill()
            await proc.wait()
            raise WorkspaceError(f"Command timed out after {timeout_seconds}s") from exc

        stdout = stdout_bytes.decode("utf-8", errors="replace")[:MAX_OUTPUT_CHARS]
        stderr = stderr_bytes.decode("utf-8", errors="replace")[:MAX_OUTPUT_CHARS]
        return {
            "exit_code": proc.returncode,
            "stdout": stdout,
            "stderr": stderr,
        }
