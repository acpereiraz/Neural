"""Project-scoped MCP registration and CLI adapters."""
import contextlib
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import threading
import time
import urllib.parse
import urllib.request
import uuid

LOCK = threading.RLock()
ACTIVE, HEALTH = {}, {}
PROVIDERS = ("gemini", "chatgpt", "claude")


def key(cwd):
    return os.path.normcase(str(Path(cwd).resolve(strict=True)))


def definition(row):
    name = row.get("name")
    if not isinstance(name, str) or not re.fullmatch("[a-zA-Z][a-zA-Z0-9_-]{0,39}", name):
        raise ValueError("Invalid MCP name")
    providers = row.get("providers", [])
    if not isinstance(providers, list) or any(p not in PROVIDERS for p in providers):
        raise ValueError("Invalid providers")
    tools = row.get("tools", [])
    if not isinstance(tools, list) or len(tools) > 100 or any(
            not isinstance(t, str) or not re.fullmatch("[A-Za-z0-9_-]{1,100}", t) for t in tools):
        raise ValueError("Invalid MCP tool list")
    result = dict(name=name, providers=providers, tools=tools)
    if row.get("url"):
        url = row["url"]
        u = urllib.parse.urlsplit(str(url))
        if not u.hostname or u.username or u.password or u.query or u.fragment or not (
                u.scheme == "https" or (u.scheme == "http" and u.hostname in ("localhost", "127.0.0.1", "::1"))):
            raise ValueError("Use an HTTPS or local HTTP URL without credentials or query parameters")
        return dict(result, url=url)
    cmd, args = row.get("command"), row.get("args", [])
    if not isinstance(cmd, str) or not cmd.strip() or not isinstance(args, list) or not all(isinstance(a, str) for a in args):
        raise ValueError("Expected an executable and a JSON array of arguments")
    if any("\0" in a for a in [cmd, *args]):
        raise ValueError("Invalid character")
    return dict(result, command=cmd, args=args)


def read(data):
    path = data / "mcp-projects.json"
    return json.loads(path.read_text(encoding="utf8")) if path.exists() else {}


def discover(cwd):
    """Read declarative settings only. Never launch a discovered executable."""
    home, root = Path.home(), Path(cwd)
    claude = Path(os.getenv("CLAUDE_CONFIG_DIR") or home / ".claude")
    codex = Path(os.getenv("CODEX_HOME") or home / ".codex")
    files = [
        ("Claude", claude / ".claude.json" if os.getenv("CLAUDE_CONFIG_DIR") else home / ".claude.json"),
        ("Claude", claude / "settings.json"), ("Claude", root / ".mcp.json"),
        ("Claude", root / ".claude/settings.local.json"),
        ("Codex", codex / "config.toml"), ("Codex", root / ".codex/config.toml"),
        ("Agy", home / ".gemini/config/mcp_config.json"),
        ("Agy", home / ".gemini/antigravity/mcp_config.json"), ("Agy", root / ".agents/mcp_config.json")]
    found, errors = {}, []
    # Plugin manifests can depend on a host-specific runtime. Inventory only.
    try:
        for plugin in (codex / "plugins/cache").glob("*/*"):
            versions = [p for p in plugin.glob("*/.mcp.json") if p.is_file()]
            if versions:
                files.append(("Codex · plugin", max(versions, key=lambda p: p.stat().st_mtime)))
        files.extend(("Agy · plugin", p) for p in (home / ".gemini/config/plugins").glob("*/mcp_config.json"))
        installed = claude / "plugins/installed_plugins.json"
        if installed.is_file():
            for installs in json.loads(installed.read_text(encoding="utf8")).get("plugins", {}).values():
                for install in installs:
                    if install.get("installPath") and (not install.get("projectPath") or
                            os.path.normcase(os.path.abspath(install["projectPath"])) == key(cwd)):
                        files.append(("Claude · plugin", Path(install["installPath"]) / ".mcp.json"))
    except (OSError, ValueError, TypeError, AttributeError):
        errors.append("Plugins")
    for provider, path in files:
        try:
            if not path.is_file() or path.stat().st_size == 0:
                continue
            if path.stat().st_size > 8_000_000 or path.is_symlink():
                raise ValueError()
            text = path.read_text(encoding="utf-8-sig")
            if path.suffix == ".toml":
                import tomllib
                obj = tomllib.loads(text)
            else:
                obj = json.loads(text)
            entries = obj.get("mcpServers", obj.get("mcp_servers", {})).copy()
            if path.name == ".claude.json":
                for folder, settings in obj.get("projects", {}).items():
                    if os.path.normcase(os.path.abspath(folder)) == key(cwd):
                        entries.update(settings.get("mcpServers", {}))
            for label, raw in entries.items():
                if not isinstance(raw, dict) or not raw or label.startswith("neural_") and "--relay" in (raw.get("args") or []):
                    continue
                uid = hashlib.sha256(f"{provider}/{path}/{label}".encode()).hexdigest()[:16]
                digest = hashlib.sha256(json.dumps(raw, sort_keys=True, default=str).encode()).hexdigest()
                url = raw.get("url") or raw.get("serverUrl") or raw.get("httpUrl")
                cmd, args = raw.get("command"), raw.get("args", [])
                row = dict(name="mcp_" + uid, source=uid, fingerprint=digest, label=label,
                           origin=provider, transport="HTTP" if url else "stdio", providers=[], tools=[])
                try:
                    if provider.endswith(" · plugin") or raw.get("disabled") or raw.get("enabled") is False or raw.get("type") == "sse":
                        raise ValueError()
                    if any(raw.get(k) for k in ("headers", "http_headers", "env_http_headers", "bearer_token_env_var",
                                                  "oauth", "cwd", "disabled_tools", "enabled_tools", "disabledTools")):
                        raise ValueError()
                    spec = definition(dict(row, url=url, command=cmd, args=args))
                    env = raw.get("env", {})
                    if not isinstance(env, dict) or not all(isinstance(v, str) for v in env.values()):
                        raise ValueError()
                    if env:
                        spec["env"] = env
                    if any("${" in x for x in [*(spec.get("args", [])), *env.values(), cmd or "", url or ""]):
                        raise ValueError()
                except (ValueError, TypeError):
                    row["unsupported"] = True
                    spec = None
                found[uid] = (row, spec)
        except (ValueError, ImportError, OSError, AttributeError, TypeError):
            errors.append(provider + " · " + path.name)
    return found, errors


def resolve(row, catalog):
    if not row.get("source"):
        return definition(row)
    meta, spec = catalog.get(row["source"], ({}, None))
    if not spec or meta["fingerprint"] != row["fingerprint"]:
        raise ValueError("MCP source changed or unavailable. Review and add again.")
    return dict(spec, providers=row["providers"], tools=row["tools"])


def manage(data, cwd, body, env, kill):
    project, op = key(cwd), body.get("op", "list")
    catalog, errors = discover(cwd)
    name = body.get("name", "")
    if not isinstance(name, str):
        raise ValueError("Invalid name")
    with LOCK:
        projects = read(data)
        rows = projects.setdefault(project, {})
        if op in ("save", "delete", "demo"):
            if op == "delete":
                rows.pop(name, None)
            elif op == "demo":
                name = "neural_demo"
                rows.setdefault(name, dict(name=name, command=sys.executable,
                    args=["-I", str(Path(__file__).resolve()), "--demo"], providers=[], tools=["neural_ping"]))
            else:
                if body.get("source"):
                    meta, spec = catalog.get(str(body["source"]), ({}, None))
                    if not spec or meta["fingerprint"] != body.get("fingerprint") or name != meta["name"]:
                        raise ValueError("MCP source changed or unavailable")
                    grant = definition(dict(body, command="reference", args=[], url=None))
                    entry = dict(meta, providers=grant["providers"], tools=grant["tools"])
                else:
                    entry = definition(body)
                previous = rows.get(name, {})
                if any(entry.get(k) != previous.get(k) for k in ("url", "command", "args", "fingerprint")):
                    HEALTH.pop((project, name), None)
                rows[name] = entry
            if op != "save" or not HEALTH.get((project, name), {}).get("ok"):
                HEALTH.pop((project, name), None)
            data.mkdir(parents=True, exist_ok=True)
            with tempfile.NamedTemporaryFile(dir=data, mode="w", encoding="utf8", delete=False) as f:
                json.dump(projects, f, indent=2)
            Path(f.name).replace(data / "mcp-projects.json")
        elif op == "test" and name in rows:
            row = rows[name]
        elif op != "list":
            raise ValueError("Unknown MCP operation or server")
    if op == "test":
        try:
            spec = resolve(row, catalog)
            tools = probe(spec, cwd, {**env, **spec.get("env", {})}, kill)
            status = dict(ok=True, tools=tools)
        except (OSError, ValueError, subprocess.SubprocessError, KeyError, TypeError, AttributeError) as exc:
            status = dict(ok=False, error=type(exc).__name__)
        with LOCK:
            if read(data).get(project, {}).get(name) == row:
                HEALTH[project, name] = dict(status, ts=time.time())
    with LOCK:
        result = []
        for n, row in read(data).get(project, {}).items():
            sessions, connected = [], []
            for k, w, names, folder in ACTIVE.values():
                if k == project and n in names:
                    sessions.append(w)
                    if (folder / (n + ".ready")).exists():
                        connected.append(w)
            result.append(dict(row, health=HEALTH.get((project, n)), active=sessions, connected=connected))
        for row in result:
            if row.get("source"):
                meta, spec = catalog.get(row["source"], ({}, None))
                row["changed"] = not spec or meta["fingerprint"] != row["fingerprint"]
        return dict(servers=result, detected=[meta for meta, _ in catalog.values()], errors=errors)


def rpc(method, idx=None, **params):
    obj = dict(jsonrpc="2.0", method=method, params=params)
    if idx is not None:
        obj["id"] = idx
    return obj


def probe(row, cwd, env, kill):
    init = rpc("initialize", 1, protocolVersion="2025-06-18", capabilities={},
               clientInfo=dict(name="Neural", version="1"))
    ready, listing = rpc("notifications/initialized"), rpc("tools/list", 2)
    if "url" in row:
        headers = {"Content-Type": "application/json", "Accept": "application/json, text/event-stream"}
        for msg in [init, ready, listing]:
            req = urllib.request.Request(row["url"], json.dumps(msg).encode(), headers)
            with urllib.request.urlopen(req, timeout=6) as response:
                if msg is ready:
                    continue
                sid = response.headers.get("Mcp-Session-Id")
                if sid:
                    headers["Mcp-Session-Id"] = sid
                if response.headers.get_content_type() == "text/event-stream":
                    result = {}
                    for _ in range(64):
                        line = response.readline(1024 * 1024)
                        if not line:
                            break
                        if line.startswith(b"data:"):
                            result = json.loads(line[5:])
                            if result.get("id") == msg["id"]:
                                break
                else:
                    result = json.loads(response.read(1024 * 1024))
                if result.get("id") != msg["id"] or "result" not in result:
                    raise ValueError("MCP handshake failed")
                headers["MCP-Protocol-Version"] = result["result"].get("protocolVersion", "2025-06-18")
    else:
        with subprocess.Popen([row["command"], *row["args"]], cwd=cwd, env=env, stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, start_new_session=True) as proc:
            guard = threading.Timer(10, lambda: kill(proc) if proc.poll() is None else None)
            guard.start()
            try:
                for msg in [init, ready, listing]:
                    proc.stdin.write(json.dumps(msg).encode() + b"\n")
                    proc.stdin.flush()
                    if msg is ready:
                        continue
                    for _ in range(64):
                        result = json.loads(proc.stdout.readline(1024 * 1024))
                        if result.get("id") == msg["id"] and "result" in result:
                            break
                    else:
                        raise ValueError("MCP handshake failed")
            finally:
                guard.cancel()
                if proc.poll() is None:
                    kill(proc)
    return [str(t["name"])[:128] for t in result["result"]["tools"][:200]]


@contextlib.contextmanager
def workspace(cwd, servers):
    folder = Path(cwd) / ".agents"
    path = folder / "mcp_config.json"
    if folder.is_symlink() or (folder.exists() and folder.resolve() != Path(cwd).resolve() / ".agents") or path.is_symlink():
        raise ValueError("Unsafe MCP workspace path")
    created = not folder.exists()
    folder.mkdir(exist_ok=True)
    old = path.read_bytes() if path.exists() else None
    obj = json.loads(old) if old is not None else {}
    entries = obj.setdefault("mcpServers", {})
    if entries.keys() & servers.keys():
        raise ValueError("MCP name already used in .agents/mcp_config.json")
    entries.update(servers)
    updated = json.dumps(obj, indent=2).encode()
    def replace(payload):
        with tempfile.NamedTemporaryFile(dir=folder, delete=False) as tmp:
            tmp.write(payload)
        Path(tmp.name).replace(path)
    replace(updated)
    try:
        yield
    finally:
        if path.exists() and path.read_bytes() == updated:
            if old is None:
                path.unlink()
            else:
                replace(old)
        if created:
            with contextlib.suppress(OSError):
                folder.rmdir()


@contextlib.contextmanager
def session(data, project, cwd, provider, mode):
    if not project or mode == "plan" or provider not in PROVIDERS:
        yield []
        return
    k = key(project)
    with LOCK:
        rows = read(data).get(k, {})
    servers, allowed = {}, {}
    catalog = discover(project)[0] if any(r.get("source") for r in rows.values()) else {}
    for name, row in rows.items():
        if provider not in row["providers"]:
            continue
        try:
            entry = resolve(row, catalog)
        except ValueError:
            # A changed reference loses its grants until the user reviews it again.
            if row.get("source"):
                continue
            raise
        if "url" in entry:
            spec = dict(serverUrl=entry["url"]) if provider == "gemini" else dict(url=entry["url"])
            if provider == "claude":
                spec["type"] = "http"
        else:
            spec = dict(command=entry["command"], args=entry["args"], env=entry.get("env", {}))
        servers["neural_" + name] = spec
        allowed["neural_" + name] = entry["tools"]
    if not servers:
        yield []
        return
    with contextlib.ExitStack() as stack:
        args = []
        folder = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix="neural-mcp-", ignore_cleanup_errors=True)))
        for name, spec in servers.items():
            if "command" in spec:
                # Keep arguments out of the workspace and observe the actual server handshake.
                config = folder / (name[7:] + ".json")
                config.write_text(json.dumps(spec), encoding="utf8")
                servers[name] = dict(command=sys.executable,
                    args=["-I", str(Path(__file__).resolve()), "--relay", str(config)])
        if provider == "gemini":
            stack.enter_context(workspace(cwd, servers))
            rules = [f"mcp({n}/{t})" for n in servers for t in allowed[n]]
            if rules:
                args = ["--settings", json.dumps(dict(permissions=dict(allow=rules)))]
        elif provider == "claude":
            args = ["--mcp-config", json.dumps(dict(mcpServers=servers))]
            rules = [f"mcp__{n}__{t}" for n in servers for t in allowed[n]]
            if rules:
                args.extend(["--allowedTools", ",".join(rules)])
        else:
            for n, spec in servers.items():
                for tool in allowed[n]:
                    args.extend(["-c", f'mcp_servers.{n}.tools.{tool}.approval_mode="approve"'])
                for field, value in spec.items():
                    args.extend(["-c", f"mcp_servers.{n}.{field}=" + json.dumps(value, ensure_ascii=False)])
        sid = uuid.uuid4().hex
        with LOCK:
            ACTIVE[sid] = (k, provider, [n[7:] for n in servers], folder)
        try:
            yield args
        finally:
            with LOCK:
                ACTIVE.pop(sid, None)


def relay(config):
    spec = json.loads(config.read_text(encoding="utf8"))
    marker = config.with_suffix(".ready")
    with subprocess.Popen([spec["command"], *spec["args"]], env={**os.environ, **spec.get("env", {})}, stdout=subprocess.PIPE) as proc:
        try:
            for line in proc.stdout:
                if b"serverInfo" in line:
                    with contextlib.suppress(ValueError, AttributeError, OSError):
                        if json.loads(line).get("result", {}).get("serverInfo"):
                            marker.touch()
                sys.stdout.buffer.write(line)
                sys.stdout.buffer.flush()
        finally:
            marker.unlink(missing_ok=True)
            if proc.poll() is None:
                proc.terminate()


def demo():
    for line in sys.stdin:
        msg = json.loads(line)
        if "id" not in msg:
            continue
        method = msg.get("method")
        reply = dict(jsonrpc="2.0", id=msg["id"])
        if method == "initialize":
            reply["result"] = dict(protocolVersion=msg["params"]["protocolVersion"], capabilities=dict(tools={}),
                                   serverInfo=dict(name="neural-demo", version="1.0"))
        elif method == "tools/list":
            reply["result"] = dict(tools=[dict(name="neural_ping", description="Return NEURAL_PONG",
                                               inputSchema=dict(type="object", properties={}))])
        elif method == "tools/call" and msg["params"]["name"] == "neural_ping":
            reply["result"] = dict(content=[dict(type="text", text="NEURAL_PONG")])
        elif method == "ping":
            reply["result"] = {}
        else:
            reply["error"] = dict(code=-32601, message="Method not found")
        print(json.dumps(reply), flush=True)


if __name__ == "__main__" and sys.argv[1:] == ["--demo"]:
    demo()

elif __name__ == "__main__" and len(sys.argv) == 3 and sys.argv[1] == "--relay":
    relay(Path(sys.argv[2]))
