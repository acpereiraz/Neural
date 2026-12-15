"""Cotas das assinaturas. Não inferir percentual a partir dos tokens do Neural."""
import datetime
import json
import math
import os
import re
import shlex
from pathlib import Path
import sys
import tempfile
import shutil
import subprocess
import threading
import time


def number(value):
    return type(value) in (float, int) and 0 <= value < 10**12


def window(group, minutes, left, reset):
    if isinstance(reset, str):
        try:
            reset = datetime.datetime.fromisoformat(reset.replace("Z", "+00:00")).timestamp()
        except (ValueError, OverflowError, OSError):
            reset = None
    return dict(group=str(group or "")[:100], minutes=minutes if number(minutes) else None,
                left=left if number(left) and left <= 100 else None, reset=reset if number(reset) else None)


def agy(data):
    rows = []
    for group in data["command"]["data"]["groups"]:
        for bucket in group["buckets"]:
            fraction = bucket.get("remaining_fraction")
            minutes = {"weekly": 10080, "5h": 300, "daily": 1440}.get(bucket.get("window"))
            label = group["name"] if minutes else f'{group["name"]} · {bucket.get("name", "")}'
            rows.append(window(label, minutes, 100 * fraction if number(fraction) else None, bucket.get("reset_time")))
    return rows


def codex(data):
    rows = []
    for key, group in (data.get("rateLimitsByLimitId") or {"codex": data.get("rateLimits")}).items():
        for slot in ("primary", "secondary"):
            limit = (group or {}).get(slot)
            if limit:
                used = limit.get("usedPercent")
                rows.append(window(group.get("limitName") or key, limit.get("windowDurationMins"),
                                   100 - used if number(used) else None, limit.get("resetsAt")))
    return rows


def claude(line):
    try:
        event = json.loads(line)
        if event.get("type") != "rate_limit_event":
            return None
        info = event["rate_limit_info"]
        kind = info.get("rateLimitType")
        minutes = {"five_hour": 300, "seven_day": 10080}.get(kind)
        used = info.get("utilization")
        left = (1 - used) * 100 if number(used) and used <= 1 else None
        return window("" if minutes else kind, minutes, left, info.get("resetsAt"))
    except (KeyError, ValueError, TypeError, AttributeError):
        return None


def save_statusline(data, folder):
    """Ponte opcional para a statusLine do Claude Code. Nunca salvar o JSON da sessão."""
    limits = data.get("rate_limits") or {}
    rows = []
    for kind, minutes in (("five_hour", 300), ("seven_day", 10080)):
        info = limits.get(kind) or {}
        used = info.get("used_percentage")
        if number(used) and used <= 100:
            rows.append(window("", minutes, 100 - used, info.get("resets_at")))
    if not rows:
        # Uma sessão nova ainda não recebeu as cotas. Não apagar a última leitura válida.
        return []
    folder.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(mode="w", dir=folder, delete=False, encoding="utf8") as tmp:
        json.dump(dict(checked=time.time(), windows=rows), tmp)
    Path(tmp.name).replace(folder / "claude-limits.json")
    return rows


def read_statusline(folder):
    try:
        saved = json.loads((folder / "claude-limits.json").read_text(encoding="utf8"))
        checked = saved["checked"]
        if number(checked) and 0 <= time.time() - checked < 900:
            return dict(checked=checked, windows=[
                window("", w["minutes"], w["left"], w["reset"]) for w in saved["windows"]
                if w["minutes"] in (300, 10080)])
    except (OSError, ValueError, KeyError, TypeError):
        pass
    return dict(checked=None, windows=[])


def usage_menu(text):
    # Só confirmar o comando local reconhecido pelo próprio Claude Code.
    return bool(re.search(r"/usage\s+Show session cost, plan usage", text, re.I))


def probe_claude(exe):
    """Executado apenas no console privado do processo auxiliar do Windows."""
    import ctypes as ct
    import struct

    kernel = ct.WinDLL("kernel32", use_last_error=True)
    kernel.GetStdHandle.restype = ct.c_void_p
    processes = (ct.c_ulong * 2)()
    if not sys.stdin.isatty() or not sys.stdout.isatty() or kernel.GetConsoleProcessList(processes, 2) != 1:
        return False
    source = ct.c_void_p(kernel.GetStdHandle(-10))
    screen = ct.c_void_p(kernel.GetStdHandle(-11))
    count = ct.c_ulong()
    buf = ct.create_unicode_buffer(16001)

    def visible():
        if not kernel.ReadConsoleOutputCharacterW(screen, buf, 16000, 0, ct.byref(count)):
            raise ct.WinError(ct.get_last_error())
        return " ".join(buf.value.split())

    def keys(chars):
        # Um par KEY_EVENT_RECORD (pressionar/soltar) por tecla no nosso CONIN$.
        events = b"".join(struct.pack("<HHIHHHHI", 1, 0, down, 1, ord(c) if ord(c) < 32 else 0,
                                      0, ord(c), 0) for c in chars for down in (1, 0))
        if not kernel.WriteConsoleInputW(source, events, len(events) // 20, ct.byref(count)):
            raise ct.WinError(ct.get_last_error())

    command = shlex.join([Path(sys.executable).as_posix(), "-I", "-X", "utf8", Path(__file__).resolve().as_posix()])
    settings = json.dumps({"statusLine": {"type": "command", "command": command}})
    folder = Path.home() / ".neural"
    start = time.time()
    cli = subprocess.Popen([exe, "--strict-mcp-config", "--setting-sources", "", "--settings", settings, "--tools", ""])
    try:
        def wait_for(condition):
            while cli.poll() is None and time.time() - start < 11:
                if condition():
                    return True
                time.sleep(.15)
            return False

        if not wait_for(lambda: "aguardando dados do plano" in visible()):
            return False
        keys("/usage")
        if not wait_for(lambda: usage_menu(visible())):
            return False
        keys("\r")
        if not wait_for(lambda: "Current week (all models)" in visible() and "% used" in visible()):
            return False
        keys("\x1b")
        return wait_for(lambda: (read_statusline(folder)["checked"] or 0) >= start)
    finally:
        if cli.poll() is None:
            keys("\x03\x03")
            try:
                cli.wait(timeout=1)
            except subprocess.TimeoutExpired:
                cli.kill()
                cli.wait()


def refresh_claude(exe, env, kill):
    startup = subprocess.STARTUPINFO()
    startup.dwFlags |= subprocess.STARTF_USESHOWWINDOW
    startup.wShowWindow = subprocess.SW_HIDE
    with subprocess.Popen([sys.executable, "-I", Path(__file__).resolve(), "--claude-usage", exe],
                          creationflags=subprocess.CREATE_NEW_CONSOLE, startupinfo=startup,
                          cwd=Path(__file__).resolve().parent, env={**env, "DISABLE_AUTOUPDATER": "1"}) as p:
        try:
            return p.wait(timeout=14) == 0
        except subprocess.TimeoutExpired:
            kill(p)
            return False


_claude_lock = threading.Lock()
_claude_next = 0


def claude_balance(command, env, kill):
    global _claude_next
    if command != "claude":
        return {"windows": []}
    folder = Path.home() / ".neural"
    data = read_statusline(folder)
    now = time.time()
    if sys.platform != "win32" or now < _claude_next or not _claude_lock.acquire(blocking=False):
        return data
    try:
        if now < _claude_next:
            return data
        # O renderer lê o arquivo a cada 5s. Não abrir o CLI a cada leitura.
        exe = shutil.which("claude.exe")
        _claude_next = now + 300
        refreshed = False
        if exe:
            try:
                refreshed = refresh_claude(exe, env, kill)
            except (OSError, subprocess.SubprocessError):
                pass
        # A temporary startup failure must not hide the balance for five minutes.
        if exe and not refreshed:
            _claude_next = now + 30
        data = read_statusline(folder)
        for row in data["windows"]:
            if row["reset"] and row["reset"] > now:
                _claude_next = min(_claude_next, row["reset"] + 3)
        return data
    finally:
        _claude_lock.release()


def codex_read(exe, env, kill):
    # JSON-RPC via stdio. Aguardar initialize antes da consulta, sem abrir conversa.
    with subprocess.Popen([exe, "app-server"], text=True, encoding="utf-8", env=env, start_new_session=True,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL) as proc:
        def send(**message):
            proc.stdin.write(json.dumps(message) + "\n")
            proc.stdin.flush()

        guard = threading.Timer(12, lambda: kill(proc) if proc.poll() is None else None)
        guard.start()
        try:
            send(id=1, method="initialize", params={"clientInfo": {"name": "neural", "version": "0.2.0"}})
            for line in proc.stdout:
                message = json.loads(line)
                if message.get("id") == 1:
                    send(method="initialized")
                    send(id=2, method="account/rateLimits/read", params={})
                if message.get("id") == 2:
                    return codex(message["result"])
            return []
        finally:
            try:
                proc.stdin.close()
                proc.wait(timeout=2)
            except (OSError, subprocess.TimeoutExpired):
                if proc.poll() is None:
                    kill(proc)
            finally:
                guard.cancel()


_cache = {}
_locks = {name: threading.Lock() for name in ("gemini", "chatgpt")}


def read(name, command, env, kill):
    expected = {"gemini": "agy", "chatgpt": "codex"}[name]
    with _locks[name]:
        now = time.time()
        old = _cache.get(name, {})
        if old.get("checked", 0) > now - 45:
            return old
        rows = []
        exe = shutil.which(expected) if command == expected else None
        if exe:
            try:
                if name == "gemini":
                    result = subprocess.run([exe, "usage", "--json"], capture_output=True, env=env, timeout=12, check=True)
                    rows = agy(json.loads(result.stdout))
                else:
                    rows = codex_read(exe, env, kill)
            except (OSError, ValueError, KeyError, AttributeError, TypeError, subprocess.SubprocessError):
                pass
        _cache[name] = dict(checked=now, windows=rows)
        return _cache[name]


def format_statusline(rows, now):
    parts = []
    for row in rows:
        label = "5h" if row["minutes"] == 300 else "Semanal"
        reset = row["reset"]
        if reset and reset <= now:
            continue
        text = f"{label}: {row['left']:.1f}% livre"
        if reset:
            minutes = math.ceil((reset - now) / 60)
            days, hours = divmod(minutes // 60, 24)
            duration = (f"{days}d " if days else "") + f"{hours}h {minutes % 60:02d}m"
            text += f" · renova em {duration}"
        parts.append(text)
    return " | ".join(parts) or "Claude · aguardando dados do plano"


if __name__ == "__main__":
    if sys.platform == "win32" and sys.argv[1:] == ["--claude-usage", shutil.which("claude.exe")]:
        sys.exit(0 if probe_claude(sys.argv[2]) else 1)
    folder = Path.home() / ".neural"
    rows = save_statusline(json.load(sys.stdin), folder)
    print(format_statusline(rows, time.time()))


def capacity(name, command, now):
    """Use only recent, applicable plan windows. Never launch a CLI on the dispatch path."""
    if command != {"gemini": "agy", "chatgpt": "codex", "claude": "claude"}.get(name):
        return None
    if name == "claude":
        data = read_statusline(Path.home() / ".neural")
    else:
        data = _cache.get(name, {})
        if not 0 <= now - data.get("checked", 0) < 150:
            return None
    best = None
    for row in data.get("windows", []):
        group = row["group"].lower()
        if name == "gemini" and "gemini" not in group:
            continue
        if name == "chatgpt" and group not in ("", "codex"):
            continue
        if name == "claude" and group:
            continue
        left, reset, minutes = row["left"], row["reset"], row["minutes"]
        if left is None or (reset is not None and reset <= now):
            continue
        # Preserve 5–40 percentage points depending on the fraction of the window still ahead.
        remaining = min(1, (reset - now) / (60 * minutes)) if reset and minutes else 0.5
        margin = left - (5 + 35 * remaining)
        if left == 0:
            margin = -100
        if best is None or margin < best["margin"]:
            best = dict(row, margin=margin)
    return best
