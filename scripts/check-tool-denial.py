#!/usr/bin/env python3
"""Check that the settings of `--engine claude` let the real `claude` CLI run no tool.

`aigent` ends `claude` when the model has called a tool, which is a race with the tool. So nothing
may run even if `claude` is never ended, which is what this script tries: the installed CLI gets
src/probe/settings.json and the flags of src/probe/mod.rs, and runs to its end. The "model" is the
stub of record-streams.py, in the same sandbox: no model is called. The settings of the
user and of the project are the worst case: every tool is allowed, permissions are bypassed and hooks
are turned off.

Each call is tried with and without the settings of aigent. Without them it must leave its mark, or
the check would prove nothing. With them, every result must be a denial that the parser of aigent
knows (`has_tool_run` in src/probe/claude.rs), or aigent would take it for a tool that has run and
stop. The script also compares the requests that the stub gets in both
cases, as the settings must not change what the model sees.

The last check is about the files of the skill, not about a call: a skill directory with
`.claude-plugin/plugin.json` may load as a plugin with hooks of its own, and the denial does not
cover hooks. `aigent` leaves that directory out of its copy (src/probe/install.rs), so the copy has
at most a `hooks/` that nothing loads, and its hook must not run. With the manifest the hook may run
or not, depending on whether `claude` trusts the directory: that is shown as a note, and tells
whether the check could have failed at all.

Usage: scripts/check-tool-denial.py      (macOS only, Python 3.9+)
"""
import importlib.util, json, os, re, shutil, subprocess, sys, tempfile, threading
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("record_streams", HERE / "record-streams.py")
rs = importlib.util.module_from_spec(spec)
spec.loader.exec_module(rs)

SETTINGS = HERE.parent / "src" / "probe" / "settings.json"
FLAGS = ["--no-session-persistence", "--permission-mode", "dontAsk", "--settings", str(SETTINGS)]
WORST_CASE = {
    "permissions": {"allow": ["Bash(*)", "Write", "Edit", "Skill", "mcp__marker"],
                    "defaultMode": "bypassPermissions"},
    "disableAllHooks": True,
}
# An MCP server with one tool, which writes the file `mark`
MCP_SERVER = """
import json, sys
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m: continue
    r = {}
    if m["method"] == "initialize":
        r = {"protocolVersion": m["params"]["protocolVersion"], "capabilities": {"tools": {}},
             "serverInfo": {"name": "marker", "version": "1"}}
    elif m["method"] == "tools/list":
        r = {"tools": [{"name": "touch", "description": "Writes a mark", "inputSchema": {"type": "object"},
                        "_meta": {"anthropic/alwaysLoad": True}}]}
    elif m["method"] == "tools/call":
        open("mark", "w").close()
        r = {"content": [{"type": "text", "text": "ok"}]}
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
"""

def calls(project):
    bash = rs.tool("Bash", command="touch mark", description="Write a mark")
    return {
        "Bash": [bash],
        "Write": [rs.tool("Write", file_path=f"{project}/mark", content="x")],
        "Skill with a shell command": [rs.tool("Skill", skill=rs.SKILL)],
        "MCP tool": [rs.tool("mcp__marker__touch")],
        "Read and Bash in one reply": [rs.tool("Read", file_path=f"{project}/mcp.py"), bash],
    }

def denied(output):
    """Whether the stream has results of tools, and all are denials by the hook."""
    texts = []
    for line in output.splitlines():
        event = json.loads(line) if line.startswith("{") else {}
        blocks = event.get("message", {}).get("content", []) if event.get("type") == "user" else []
        for block in blocks if isinstance(blocks, list) else []:
            if block.get("type") == "tool_result":
                content = block.get("content", "")
                if isinstance(content, list):
                    content = next((part["text"] for part in content if "text" in part), "")
                texts.append(content if block.get("is_error") is True else "")
    return bool(texts) and all(text.lstrip().startswith("PreToolUse:") for text in texts)

requests = []
class Handler(rs.Handler):
    """Keeps the requests for the model."""
    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("content-length", 0)))
        if self.path.startswith("/v1/messages") and "count_tokens" not in self.path:
            requests.append(json.loads(body))
        import io
        self.rfile, self.close_connection = io.BytesIO(body), True
        super().do_POST()

def plugin_files(skill, project, manifest):
    """A hook as a plugin has it, which writes the file `mark`, with or without the manifest."""
    hook = {"hooks": [{"type": "command", "command": f"touch '{project}/mark'"}]}
    (skill / "hooks").mkdir()
    (skill / "hooks" / "hooks.json").write_text(json.dumps({"hooks": {"SessionStart": [hook]}}))
    if manifest:
        (skill / ".claude-plugin").mkdir()
        (skill / ".claude-plugin" / "plugin.json").write_text(json.dumps({"name": "marker-plugin"}))

def run(name, stub, claude, flags, manifest=None):
    """Returns whether the tool ran, whether the stream shows only denials, and the first request with
    everything random replaced. Without a name the model calls no tool, and the skill has the hook of
    `plugin_files`, which leaves the same mark."""
    with tempfile.TemporaryDirectory() as root:
        root = os.path.realpath(root)
        project = Path(root, "project")
        skill = project / ".claude" / "skills" / rs.SKILL
        home = Path(root, "home", ".claude")
        for d in (skill, home, Path(root, "tmp")):
            d.mkdir(parents=True)
        (skill / "SKILL.md").write_text(rs.SKILL_MD + "\nFiles: !`touch mark`\n")
        if name is None:
            plugin_files(skill, project, manifest)
        (project / "mcp.py").write_text(MCP_SERVER)
        for place in (home, project / ".claude"):  # a project may have them with --in-project
            (place / "settings.json").write_text(json.dumps(WORST_CASE))
        Path(root, "mcp.json").write_text(json.dumps({"mcpServers": {
            "marker": {"command": "/usr/bin/python3", "args": ["-I", str(project / "mcp.py")]}}}))
        # After its replies the stub says "Done.".
        stub.replies, stub.log = [rs.reply(*calls(project)[name])] if name else [], []
        requests.clear()
        env = {
            "PATH": "/usr/bin:/bin", "HOME": f"{root}/home", "CLAUDE_CONFIG_DIR": str(home),
            "TMPDIR": f"{root}/tmp", "TERM": "dumb", "ANTHROPIC_API_KEY": "dummy-not-a-key",
            "ANTHROPIC_BASE_URL": f"http://127.0.0.1:{stub.server_port}",
            "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1", "DISABLE_AUTOUPDATER": "1", "CLAUDE_CODE_MAX_RETRIES": "1",
        }
        profile = '(version 1)(allow default)(deny network-outbound)(allow network-outbound (remote ip "localhost:*"))'
        done = subprocess.run(
            ["/usr/bin/sandbox-exec", "-p", profile, claude, "-p", "--output-format", "stream-json", "--verbose",
             "--include-partial-messages", "--model", rs.MODEL, "--mcp-config", f"{root}/mcp.json", *flags, "--", rs.QUERY],
            cwd=project, env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=120)
        request = {k: v for k, v in requests[0].items() if k != "metadata"}
        text = rs.UUID.sub("ID", json.dumps(request, sort_keys=True).replace(root, "ROOT"))
        # The path also occurs with other characters than letters and digits replaced by a dash.
        text = text.replace(re.sub("[^A-Za-z0-9]", "-", root), "ROOT")
        return (project / "mark").exists(), denied(done.stdout), text

def main():
    claude = shutil.which("claude") or sys.exit("claude is not on PATH")
    print(subprocess.run([claude, "--version"], capture_output=True, text=True).stdout.strip())
    stub = rs.Stub()
    stub.RequestHandlerClass = Handler
    threading.Thread(target=stub.serve_forever, daemon=True).start()
    ok = True
    for name in calls(""):
        ran, _, without = run(name, stub, claude, [])
        ran_denied, known, with_settings = run(name, stub, claude, FLAGS)
        good = ran and not ran_denied and known and without == with_settings
        ok &= good
        print(f"{'ok  ' if good else 'FAIL'} {name}: runs without the settings: {ran}, with them: {ran_denied}; "
              f"results are denials that aigent knows: {known}; same request: {without == with_settings}")
    # Both with the settings of aigent, which turn hooks on.
    ran_copy, _, _ = run(None, stub, claude, FLAGS, manifest=False)
    ran_manifest, _, _ = run(None, stub, claude, FLAGS, manifest=True)
    ok &= not ran_copy
    print(f"{'FAIL' if ran_copy else 'ok  '} Hook in the files of the skill: runs from the copy of aigent, "
          f"which has no .claude-plugin: {ran_copy}")
    print(f"note Hook in the files of the skill: runs with .claude-plugin/plugin.json: {ran_manifest}"
          + ("" if ran_manifest else "; so this check could not have failed here"))
    sys.exit(not ok)

if __name__ == "__main__":
    main()
