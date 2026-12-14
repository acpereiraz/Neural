"""Cotas das assinaturas. Não inferir percentual a partir dos tokens do Neural."""
import datetime
import json
import math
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
    folder = Path.home() / ".neural"
    rows = save_statusline(json.load(sys.stdin), folder)
    print(format_statusline(rows, time.time()))
