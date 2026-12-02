# Trussium Runtime Integration

Register the sandbox tools in Trussium using `RemoteMCPTool` and gate
side-effecting tools with `ToolPolicyAdapter`:

```python
import os
from pydantic import BaseModel, ConfigDict
from trussium.app import create_application
from trussium.tools import (
    RegisteredTool,
    RemoteMCPTool,
    ToolAuthorizationDecision,
    ToolAuthorizationRequest,
    ToolAuthorizationResult,
    ToolExecutor,
    ToolRegistry,
)


class ReadFileArgs(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)
    path: str
    start_line: int = 1
    end_line: int = 200


class RunCommandArgs(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)
    command: str
    timeout_seconds: int = 30


class SandboxPolicyAdapter:
    async def authorize(self, request: ToolAuthorizationRequest) -> ToolAuthorizationResult:
        if request.tool_name in {
            "write_file",
            "edit_file",
            "run_command",
            "browser_click",
            "browser_type",
            "desktop_click",
            "desktop_type",
            "desktop_hotkey",
            "desktop_scroll",
            "app_focus",
        }:
            return ToolAuthorizationResult(
                decision=ToolAuthorizationDecision.APPROVAL_REQUIRED,
                reason="side_effecting_sandbox_action",
            )
        return ToolAuthorizationResult(
            decision=ToolAuthorizationDecision.ALLOW,
            reason="read_only_sandbox_action",
        )


sandbox_url = os.environ.get("MCP_SANDBOX_URL", "http://127.0.0.1:8080/v1/mcp")
sandbox_token = os.environ["MCP_SANDBOX_TOKEN"]

registry = ToolRegistry(
    (
        RegisteredTool(
            "read_file",
            ReadFileArgs,
            RemoteMCPTool(endpoint=sandbox_url, tool_name="read_file", bearer_token=sandbox_token),
        ),
        RegisteredTool(
            "run_command",
            RunCommandArgs,
            RemoteMCPTool(endpoint=sandbox_url, tool_name="run_command", bearer_token=sandbox_token),
        ),
    )
)

app = create_application(
    tool_executor=ToolExecutor(registry, policy_adapter=SandboxPolicyAdapter())
)
```
