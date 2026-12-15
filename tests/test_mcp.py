import json
import threading
import subprocess
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import neural
import neural_mcp as m


class MCP(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.data = Path(tmp.name)
        self.cwd = self.data / "example"
        self.cwd.mkdir()
        self.row = self.call(op="demo")["servers"][0]

    def call(self, **params):
        return m.manage(self.data, self.cwd, params, neural.clean_env(), neural.kill_tree)

    def test_handshake_and_permissions(self):
        self.assertEqual(self.call(op="test", name="neural_demo")["servers"][0]["health"]["tools"], ["neural_ping"])
        self.row["providers"] = list(m.PROVIDERS)
        self.call(op="save", **self.row)
        for provider in m.PROVIDERS:
            with m.session(self.data, self.cwd, self.cwd, provider, "edits") as args:
                self.assertIn("neural_ping", str(args))
                self.assertEqual(self.call()["servers"][0]["active"], [provider])
            with m.session(self.data, self.cwd, self.cwd, provider, "plan") as args:
                self.assertEqual(args, [])
            with m.session(self.data, self.data, self.data, provider, "edits") as args:
                self.assertEqual(args, [])
        self.assertFalse(self.call()["servers"][0]["active"])
        self.assertFalse((self.cwd / ".agents").exists())
        self.assertEqual(self.call(op="delete", name=self.row["name"])["servers"], [])

    def test_workspace_restore_on_failure(self):
        f = self.cwd / ".agents/mcp_config.json"
        f.parent.mkdir()
        old = b'{"mcpServers":{"other":{}}}'
        f.write_bytes(old)
        with self.assertRaises(RuntimeError):
            with m.workspace(self.cwd, {"demo": {}}):
                self.assertEqual(set(json.loads(f.read_bytes())["mcpServers"]), {"other", "demo"})
                raise RuntimeError()
        self.assertEqual(f.read_bytes(), old)
        with self.assertRaises(ValueError):
            with m.workspace(self.cwd, {"other": {}}):
                pass

    def test_invalid_grants(self):
        for change in [dict(tools=["*"]), dict(providers=["fake"]), dict(name="../x"),
                       dict(url="https://test.invalid/?token=key"), dict(args="bad")]:
            with self.assertRaises(ValueError):
                self.call(op="save", **{**self.row, **change})

    def test_http_session(self):
        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def do_POST(self):
                req = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                if req["method"] != "initialize" and self.headers.get("Mcp-Session-Id") != "trial":
                    self.send_error(400)
                    return
                self.send_response(200)
                self.send_header("Mcp-Session-Id", "trial")
                self.send_header("Content-Type", "application/json")
                self.end_headers()
                if "id" in req:
                    payload = dict(tools=[dict(name="test_http")]) if req["id"] == 2 else dict(protocolVersion="2025-06-18")
                    self.wfile.write(json.dumps(dict(jsonrpc="2.0", id=req["id"], result=payload)).encode())

        with HTTPServer(("127.0.0.1", 0), Handler) as srv:
            threading.Thread(target=srv.serve_forever, daemon=True).start()
            try:
                self.call(op="save", name="local", url=f"http://127.0.0.1:{srv.server_port}/mcp")
                status = self.call(op="test", name="local")["servers"][-1]["health"]
                self.assertEqual(status["tools"], ["test_http"])
            finally:
                srv.shutdown()

    def test_live_relay(self):
        self.row["providers"] = ["claude"]
        self.call(op="save", **self.row)
        with m.session(self.data, self.cwd, self.cwd, "claude", "edits") as flags:
            server = next(iter(json.loads(flags[1])["mcpServers"].values()))
            with subprocess.Popen([server["command"], *server["args"]], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
                guard = threading.Timer(8, proc.kill)
                guard.start()
                try:
                    msg = m.rpc("initialize", 1, protocolVersion="2025-06-18")
                    proc.stdin.write(json.dumps(msg).encode() + b"\n")
                    proc.stdin.flush()
                    self.assertIn("serverInfo", json.loads(proc.stdout.readline())["result"])
                    self.assertEqual(self.call()["servers"][0]["connected"], ["claude"])
                    proc.stdin.close()
                    proc.wait(timeout=5)
                finally:
                    guard.cancel()
                    if proc.poll() is None:
                        proc.kill()
            self.assertFalse(self.call()["servers"][0]["connected"])

    def test_discovery_is_scoped_and_never_exports_environment(self):
        from unittest.mock import patch
        import os
        home = self.data / "home"
        home.mkdir()
        (home / ".codex").mkdir()
        (home / ".codex/config.toml").write_text('[mcp_servers.example]\ncommand="demo"\n[mcp_servers.example.env]\nSECRET="private-value"')
        (home / ".claude.json").write_text(json.dumps(dict(projects={str(self.cwd):dict(mcpServers={"same":dict(command="demo")})})))
        path = self.cwd / ".agents/mcp_config.json"
        path.parent.mkdir()
        path.write_text(json.dumps(dict(mcpServers={"same":dict(serverUrl="http://localhost:3845/mcp")})))
        with patch.object(Path, "home", return_value=home), patch.dict(os.environ, {"CODEX_HOME":"", "CLAUDE_CONFIG_DIR":""}):
            detected = self.call()["detected"]
            self.assertEqual({x["origin"] for x in detected}, {"Agy","Claude","Codex"})
            self.assertNotIn("private-value", json.dumps(detected))
            self.assertEqual(len(m.discover(self.data)[0]), 1)
            chosen = next(x for x in detected if x["origin"] == "Codex")
            chosen["providers"] = ["claude"]
            self.call(op="save", **chosen)
            self.assertNotIn("private-value", (self.data / "mcp-projects.json").read_text())
            with m.session(self.data, self.cwd, self.cwd, "claude", "edits") as flags:
                self.assertNotIn("private-value", str(flags))
                self.assertTrue(flags)
            (home / ".codex/config.toml").write_text('[mcp_servers.example]\ncommand="changed"')
            with m.session(self.data, self.cwd, self.cwd, "claude", "edits") as flags:
                self.assertEqual(flags, [])
            self.assertTrue(self.call()["servers"][-1]["changed"])
