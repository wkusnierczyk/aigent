#!/usr/bin/env python3
"""Record `claude -p` event streams into tests/fixtures/streams/ without calling a model.

The installed `claude` CLI runs against a stub of the Messages API in this process. No model is
behind it: each scenario is a fixed list of replies. The CLI gets an empty environment, a throwaway
home and config directory, a dummy key and a localhost base URL, and macOS `sandbox-exec` denies it
every connection that is not to localhost. See tests/fixtures/streams/README.md.

Usage: scripts/record-streams.py [--raw DIR] [scenario ...]      (macOS only, Python 3.9+)
"""
import argparse, json, os, re, shutil, subprocess, sys, tempfile, threading, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "tests" / "fixtures" / "streams"
SKILL = "trip-planner-1a2b3c4d"
QUERY = "Plan a weekend in Lisbon for two people"
QUERIES = {"local-command": "/compact"}  # scenarios that need another query
MODEL = "claude-sonnet-5-5"
SKILL_MD = f"""---
name: {SKILL}
description: Plans trips and weekend breaks. Use when the user asks for a travel itinerary.
---

# Trip planner

List three sights per day.
"""

# --- Replies the stub can stream ------------------------------------------------------------------

def text(t):
    return {"type": "text", "text": ""}, [{"type": "text_delta", "text": p} for p in pieces(t, 3)]

def thinking(t):
    deltas = [{"type": "thinking_delta", "thinking": p} for p in pieces(t, 3)]
    return {"type": "thinking", "thinking": "", "signature": ""}, deltas + [{"type": "signature_delta", "signature": "c3R1Yg=="}]

def tool(name, parts=1, **args):
    deltas = [{"type": "input_json_delta", "partial_json": p} for p in ["", *pieces(json.dumps(args), parts)]]
    return {"type": "tool_use", "id": None, "name": name, "input": {}}, deltas

def raw_tool(name, raw):
    """A tool call with the given text as its input, which need not be valid JSON."""
    return {"type": "tool_use", "id": None, "name": name, "input": {}}, [{"type": "input_json_delta", "partial_json": raw}]

def pieces(s, n):
    size = -(-len(s) // n)
    return [s[i:i + size] for i in range(0, len(s), size)]

def reply(*blocks, stop=None, cut=False):
    """A streamed reply. `cut` ends it early, with an SSE error event before the last block ends."""
    return {"blocks": blocks, "stop": stop, "cut": cut}

def error(status, kind, message):
    return {"status": status, "body": {"type": "error", "error": {"type": kind, "message": message}}}

def scenarios(project):
    """The replies of each scenario, in order. After the last one the stub says "Done."."""
    skill_md = f"{project}/.claude/skills/{SKILL}/SKILL.md"
    use_skill = tool("Skill", skill=SKILL)
    overloaded = [error(529, "overloaded_error", "Overloaded")] * 9
    return {
        "skill": [reply(use_skill)],
        "skill-split-input": [reply(tool("Skill", parts=9, skill=SKILL, args="Lisbon, two people"))],
        "read-skill-md": [reply(tool("Read", file_path=skill_md))],
        "thinking-then-skill": [reply(thinking("A travel request, so the trip planner fits."), use_skill)],
        "text-then-skill": [reply(text("I'll use the trip planner for this."), use_skill)],
        "other-tool-first": [reply(tool("Bash", command="ls", description="List files")), reply(use_skill)],
        "other-skill": [reply(tool("Skill", skill="no-such-skill", args=f"not {SKILL}"))],
        "read-other-file": [reply(tool("Read", file_path=f"{project}/notes.md")), reply(use_skill)],
        "parallel-tools": [reply(tool("Read", file_path=f"{project}/notes.md"), use_skill)],
        "unreadable-input": [reply(raw_tool("Skill", '{"skill": "trip-pl'))],
        "text-only": [reply(text("Day one: Alfama and the castle."))],
        "empty-then-skill": [reply(), reply(use_skill)],
        "max-tokens-then-skill": [reply(text("Day one: Alfama"), stop="max_tokens"), reply(use_skill)],
        "refusal": [reply(stop="refusal")] * 9,
        "api-error": [error(401, "authentication_error", "invalid x-api-key")] * 9,
        "api-error-retried": [overloaded[0], reply(use_skill)],
        "api-error-mid-text": [reply(text("Let me look at"), cut=True), *overloaded],
        "api-error-mid-text-retried": [reply(text("Let me look at"), cut=True), reply(use_skill)],
        "api-error-mid-tool-retried": [reply(use_skill, cut=True), reply(text("Day one: Alfama."))],
        "api-error-mid-other-tool-retried": [reply(raw_tool("Bash", '{"command": "l'), cut=True), reply(use_skill)],
        "local-command": [],
    }

# --- The stub -------------------------------------------------------------------------------------

class Stub(ThreadingHTTPServer):
    daemon_threads = True
    def __init__(self):
        super().__init__(("127.0.0.1", 0), Handler)
        self.replies, self.log, self.lock = [], [], threading.Lock()

class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args): pass

    def send(self, status, body):
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def other(self):
        self.server.log.append(f"{self.command} {self.path}")
        self.send(404, error(404, "not_found_error", "stub")["body"])
    do_GET = do_HEAD = do_PUT = do_DELETE = other

    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers.get("content-length", 0))) or b"{}")
        with self.server.lock:
            self.server.log.append(f"POST {self.path} stream={request.get('stream')} tools={len(request.get('tools', []))}")
            number = len(self.server.log)
            if not self.path.startswith("/v1/messages") or "count_tokens" in self.path:
                return self.send(404, error(404, "not_found_error", "stub")["body"])
            answer = self.server.replies.pop(0) if self.server.replies else reply(text("Done."))
        if "status" in answer:
            return self.send(answer["status"], answer["body"])
        blocks = answer["blocks"]
        stop = answer["stop"] or ("tool_use" if any(b["type"] == "tool_use" for b, _ in blocks) else "end_turn")
        usage = {"input_tokens": 1, "output_tokens": 1}
        message = {"id": f"msg_stub{number}", "type": "message", "role": "assistant", "model": request["model"],
                   "content": [], "stop_reason": None, "stop_sequence": None, "usage": usage}
        if not request.get("stream"):
            content = []
            for i, (block, deltas) in enumerate(blocks):
                if block["type"] == "tool_use":
                    raw = "".join(d["partial_json"] for d in deltas)
                    content.append({**block, "id": f"toolu_stub{number}_{i}", "input": json.loads(raw)})
                elif block["type"] == "text":
                    content.append({"type": "text", "text": "".join(d["text"] for d in deltas)})
            return self.send(200, {**message, "content": content, "stop_reason": stop})
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.end_headers()
        self.event("message_start", message=message)
        for i, (block, deltas) in enumerate(blocks):
            if block["type"] == "tool_use":
                block = {**block, "id": f"toolu_stub{number}_{i}"}
            self.event("content_block_start", index=i, content_block=block)
            for delta in deltas:
                self.event("content_block_delta", index=i, delta=delta)
            if answer["cut"] and i == len(blocks) - 1:
                return self.event("error", error={"type": "api_error", "message": "stub cut the stream"})
            self.event("content_block_stop", index=i)
        self.event("message_delta", delta={"stop_reason": stop, "stop_sequence": None}, usage={"output_tokens": 1})
        self.event("message_stop")

    def event(self, name, **fields):
        self.wfile.write(f"event: {name}\ndata: {json.dumps({'type': name, **fields})}\n\n".encode())
        self.wfile.flush()
        time.sleep(0.01)

# --- Scrubbing ------------------------------------------------------------------------------------

UUID = re.compile(r"[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}")
# Fields kept of the two events that describe the machine and the session
KEEP = {
    "init": ["type", "subtype", "cwd", "session_id", "model", "permissionMode", "claude_code_version", "uuid"],
    "result": ["type", "subtype", "is_error", "api_error_status", "num_turns", "result", "stop_reason",
               "terminal_reason", "session_id", "uuid"],
}

def steady(value):
    """Drop what changes from one recording to the next: timestamps and durations."""
    if isinstance(value, dict):
        return {k: steady(v) for k, v in value.items() if k != "timestamp" and not k.endswith("_ms")}
    return [steady(v) for v in value] if isinstance(value, list) else value

def scrub(line, root, port):
    event = json.loads(line)
    keep = KEEP.get(event.get("subtype") if event["type"] == "system" else event["type"])
    if keep:
        event = {k: event[k] for k in keep if k in event}
    out = json.dumps(steady(event), ensure_ascii=False, separators=(",", ":"))
    for path in (os.path.realpath(root), root):
        out = out.replace(path, "/work")
    out = out.replace(f"127.0.0.1:{port}", "127.0.0.1:8182")
    return UUID.sub("00000000-0000-0000-0000-000000000000", out)

# --- Recording ------------------------------------------------------------------------------------

def record(name, stub, root, claude, raw):
    project = f"{root}/project"
    shutil.rmtree(root, ignore_errors=True)
    skill_dir = Path(project, ".claude", "skills", SKILL)
    skill_dir.mkdir(parents=True)
    (skill_dir / "SKILL.md").write_text(SKILL_MD)
    Path(project, "notes.md").write_text("Lisbon notes\n")
    for d in ("home", "tmp"):
        Path(root, d).mkdir()
    stub.replies, stub.log = list(scenarios(project)[name]), []
    env = {
        "PATH": "/usr/bin:/bin", "HOME": f"{root}/home", "CLAUDE_CONFIG_DIR": f"{root}/home/.claude",
        "TMPDIR": f"{root}/tmp", "TERM": "dumb", "ANTHROPIC_API_KEY": "dummy-not-a-key",
        "ANTHROPIC_BASE_URL": f"http://127.0.0.1:{stub.server_port}",
        "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1", "DISABLE_AUTOUPDATER": "1", "CLAUDE_CODE_MAX_RETRIES": "1",
    }
    profile = '(version 1)(allow default)(deny network-outbound)(allow network-outbound (remote ip "localhost:*"))'
    done = subprocess.run(
        ["/usr/bin/sandbox-exec", "-p", profile, claude, "-p", QUERIES.get(name, QUERY), "--output-format", "stream-json", "--verbose",
         "--include-partial-messages", "--model", MODEL],
        cwd=project, env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=120)
    if raw:
        Path(raw, f"{name}.jsonl").write_text(done.stdout)
        Path(raw, f"{name}.stderr").write_text(done.stderr)
    lines = [scrub(l, root, stub.server_port) for l in done.stdout.splitlines() if l.strip()]
    print(f"{name}: exit {done.returncode}, {len(lines)} lines, stub saw {stub.log}")
    return "\n".join(lines) + "\n"

def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--raw", help="also keep the unscrubbed streams in this directory")
    parser.add_argument("names", nargs="*")
    args = parser.parse_args()
    claude = shutil.which("claude") or sys.exit("claude is not on PATH")
    stub = Stub()
    threading.Thread(target=stub.serve_forever, daemon=True).start()
    with tempfile.TemporaryDirectory() as root:
        for name in args.names or scenarios(""):
            Path(OUT, f"{name}.jsonl").write_text(record(name, stub, f"{root}/run", claude, args.raw))

if __name__ == "__main__":
    main()
