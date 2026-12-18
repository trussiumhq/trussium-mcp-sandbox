"""Tests for workspace-jailed coding tools."""

from __future__ import annotations

import asyncio
from pathlib import Path

import pytest

from trussium_mcp_sandbox.workspace import WorkspaceError, WorkspaceToolbox


def test_workspace_read_write_edit_and_search(tmp_path: Path) -> None:
    box = WorkspaceToolbox(tmp_path)

    written = box.write_file("src/hello.py", "print('hello')\n")
    assert written["bytes_written"] == 15

    edited = box.edit_file("src/hello.py", "hello", "trussium")
    assert edited["replacements"] == 1

    read = box.read_file("src/hello.py")
    assert read["content"] == "print('trussium')"

    search = box.search_files("trussium")
    assert search["matches"] == [{"path": "src/hello.py", "line": 1, "text": "print('trussium')"}]


def test_workspace_blocks_path_traversal_and_absolute_paths(tmp_path: Path) -> None:
    box = WorkspaceToolbox(tmp_path)

    with pytest.raises(WorkspaceError, match="Absolute paths"):
        box.read_file("/etc/passwd")

    with pytest.raises(WorkspaceError, match="escapes workspace root"):
        box.read_file("../secret.txt")


def test_workspace_run_command(tmp_path: Path) -> None:
    box = WorkspaceToolbox(tmp_path)
    result = asyncio.run(box.run_command("echo ok"))
    assert result["exit_code"] == 0
    assert result["stdout"] == "ok\n"


def test_get_workspace_info_returns_canonical_root_without_shell(tmp_path: Path) -> None:
    box = WorkspaceToolbox(tmp_path)
    assert box.get_workspace_info() == {"working_directory": str(tmp_path.resolve())}
