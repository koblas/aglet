#!/usr/bin/env python3
"""Serves the G1 harness's tools to `claude -p` over MCP: stdio, JSON-RPC, one message a line.

    tools_mcp.py --lang agl --ws DIR --agl BIN --root DIR --seed N --log FILE --limit N [--labels a|b|c]

The tools, their argv, their path checks and their scrubbed environment are harness.py's own
(`TOOLS`, `call_tool`, `Env`): the model gets the same tools under the API backend and under
`claude-code`. Every command run is appended to --log as one JSON line, for the run record.
`claude -p` starts one server per call, and the harness makes one call per round, so the server
counts the round's tool calls and refuses any past --limit.

Standard library only. Run with `python3 -I`, as models.py does.
"""

import argparse
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import harness  # noqa: E402
from models import INSTRUCTION_FILES  # noqa: E402

PROTOCOL = "2025-06-18"


def tool_list(lang):
    return [
        {"name": t["name"], "description": t["description"], "inputSchema": t["input_schema"]}
        for t in harness.TOOLS[lang]
    ]


class Server:
    def __init__(self, lang, ws, env, seed, log, limit):
        self.lang, self.ws, self.env, self.log, self.limit = lang, Path(ws), env, log, limit
        self.cmds = harness.commands(lang, env, seed)
        self.names = {t["name"] for t in harness.TOOLS[lang]}
        self.calls = 0

    def record(self, inv):
        self.log.write(json.dumps(inv) + "\n")
        self.log.flush()

    def call(self, params):
        name, args = params.get("name"), params.get("arguments") or {}
        self.calls += 1
        if self.calls > self.limit:
            return harness.TOOL_LIMIT_TEXT, True
        if name not in self.names:
            return f"no tool named {name}", True
        if not isinstance(args, dict):
            return "arguments must be an object", True
        if name == "write_file" and Path(str(args.get("path", ""))).name in INSTRUCTION_FILES:
            # Claude Code would read it as instructions on the next round.
            return f"{Path(str(args.get('path'))).name} is reserved; use another name", True
        try:
            return harness.call_tool(self.ws, self.lang, self.env, self.cmds, name, args, self.record)
        except Exception as e:  # noqa: BLE001 - a bad call is the model's error, never the server's end
            return f"tool failed: {type(e).__name__}: {e}", True

    def handle(self, msg):
        """The reply to one message, or None for a notification."""
        mid, method = msg.get("id"), msg.get("method")
        if mid is None:
            return None
        if method == "initialize":
            asked = (msg.get("params") or {}).get("protocolVersion")
            result = {
                "protocolVersion": asked or PROTOCOL,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "g1", "version": "1"},
            }
        elif method == "tools/list":
            result = {"tools": tool_list(self.lang)}
        elif method == "tools/call":
            text, err = self.call(msg.get("params") or {})
            result = {"content": [{"type": "text", "text": text}], "isError": err}
        elif method == "ping":
            result = {}
        else:
            return {"jsonrpc": "2.0", "id": mid, "error": {"code": -32601, "message": f"no method {method}"}}
        return {"jsonrpc": "2.0", "id": mid, "result": result}

    def serve(self, inp, out):
        for line in inp:
            if not line.strip():
                continue
            try:
                msg = json.loads(line)
                if not isinstance(msg, dict):
                    raise ValueError("not an object")
            except ValueError:
                reply = {"jsonrpc": "2.0", "id": None, "error": {"code": -32700, "message": "parse error"}}
            else:
                reply = self.handle(msg)
            if reply is not None:
                out.write(json.dumps(reply) + "\n")
                out.flush()


def main(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("--lang", choices=sorted(harness.TOOLS), required=True)
    ap.add_argument("--ws", required=True)
    ap.add_argument("--agl", required=True)
    ap.add_argument("--root", required=True)
    ap.add_argument("--seed", type=int, required=True)
    ap.add_argument("--log", required=True)
    ap.add_argument("--limit", type=int, default=harness.TOOL_CALLS_PER_ROUND)
    ap.add_argument("--labels", choices=sorted(harness.variants.RULE), help="the label experiment's variant (#672)")
    a = ap.parse_args(argv)
    env = harness.Env(a.agl, a.root, a.labels)
    with open(a.log, "a") as log:
        Server(a.lang, a.ws, env, a.seed, log, a.limit).serve(sys.stdin, sys.stdout)
    return 0


if __name__ == "__main__":
    sys.exit(main())
