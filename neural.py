"""Neural: Gemini (Anjo) -> ChatGPT (Arcanjo) -> Claude (Serafim), via os CLIs logados nas assinaturas. Sem API."""
import argparse
import json
import os
import re
import secrets
import shutil
import signal
import subprocess
import sys
import threading
import time
import uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).parent
CONFIG = json.loads((ROOT / "config.json").read_text(encoding="utf-8"))
EVENTS = ROOT / "events.jsonl"  # feed da live view; contém o texto das tarefas, não publique
# Variáveis que fariam um CLI cobrar por API/Vertex/proxy em vez do plano, ou herdar uma sessão Claude Code mãe.
STRIP = re.compile(r"^(CLAUDE|ANTHROPIC_|OPENAI_|GOOGLE_GENAI_|GOOGLE_CLOUD_|"
                   r"(CODEX_API_KEY|GEMINI_API_KEY|GOOGLE_API_KEY|GOOGLE_APPLICATION_CREDENTIALS)$)", re.I)
KEEP = {"CLAUDE_CONFIG_DIR", "CLAUDE_CODE_GIT_BASH_PATH", "CLAUDE_CODE_OAUTH_TOKEN"}  # o token OAuth é do plano
# Falhas de infraestrutura: não são culpa da tarefa, então não viram "motivo" para a próxima IA.
INFRA = [("quota", r"usage limit|rate.?limit|\b429\b|RESOURCE_EXHAUSTED|quota|credit balance"),
         ("auth", r"auth method|not logged in|log ?in again|/login|\b401\b|unauthori[sz]ed")]
WORKER_RULE = ("Você faz parte de uma equipe de IAs. Se a tarefa estiver além da sua capacidade, "
               "responda apenas com uma linha começando por 'ESCALAR:' seguida do motivo.\n\nTAREFA:\n")
RUN = ""
# A página do chat recebe este token; outro site aberto no navegador não consegue lê-lo para mandar tarefas.
TOKEN = secrets.token_urlsafe(16)
BUSY = threading.Lock()  # uma tarefa por vez


def clean_env():
    return {k: v for k, v in os.environ.items() if k.upper() in KEEP or not STRIP.match(k)}


def emit(kind, **data):
    with EVENTS.open("a", encoding="utf-8") as f:
        f.write(json.dumps({"v": 1, "ts": time.time(), "run": RUN, "type": kind, **data}, ensure_ascii=False) + "\n")


def agent_for(level):
    tier = CONFIG["tiers"][(level - 1) // 3]
    return tier, tier["agents"][(level - 1) % 3]


def parse_level(text):
    m = re.search(r'"level"\s*:\s*"?(\d+)', text)
    return int(m.group(1)) if m and 1 <= int(m.group(1)) <= 9 else None


def next_level(level, infra=False):
    """Próxima IA no mesmo subnível (Neon -> GPT-High -> Opus). No Claude, a última chance é o Opus."""
    if level <= 6:
        return level + 3
    return 10 if infra or level == 9 else 9  # 10 = acabou


def status_of(rc, out, err):
    if rc == 0:
        return "escalate" if not out or re.match(r"\W*ESCALAR:", out, re.I) else "ok"
    return next((kind for kind, pat in INFRA if re.search(pat, out + "\n" + err, re.I)), "error")


def tokens_of(spec, out, err):
    """Extrai resposta e total de tokens: JSON do agy/claude, rodapé 'tokens used' do codex."""
    m = re.search(r"tokens used\s+([\d.,]+)", err)
    tokens = int(re.sub(r"\D", "", m.group(1))) if m else None
    if spec.get("json"):
        try:
            data = json.loads(out)
        except ValueError:
            return out, err, tokens  # o CLI caiu antes de emitir JSON: fica o texto cru
        usage = data.get("usage") or {}
        tokens = usage.get("total_tokens") or sum(v for k, v in usage.items()
                                                  if k.endswith("tokens") and isinstance(v, int)) or None
        out, err = str(data.get(spec["json"]) or ""), "\n".join(filter(None, [err, str(data.get("error") or "")]))
    return out, err, tokens


def run_cli(warrior, args, prompt, cwd, timeout):
    spec = CONFIG["warriors"][warrior]
    cmd = spec["cmd"]
    exe = shutil.which(cmd[0])
    if not exe:
        raise FileNotFoundError(f"CLI '{cmd[0]}' não está no PATH (instale e faça login, veja README.md)")
    env = clean_env()
    # Prompt pelo stdin, salvo se o CLI só aceita argumento ({prompt}): só para .exe nativo,
    # porque nos shims .cmd do npm o cmd.exe quebraria aspas.
    # shortcut: argumento é limitado a ~32k caracteres no Windows; trocar por --input-format stream-json se estourar.
    as_arg = "{prompt}" in cmd
    argv = [exe, *(prompt if a == "{prompt}" else a for a in cmd[1:]), *args]
    p = subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                         stderr=subprocess.PIPE, text=True, encoding="utf-8", errors="replace",
                         cwd=cwd, env=env, start_new_session=True)
    try:
        out, err = p.communicate(None if as_arg else prompt, timeout=timeout)
    except subprocess.TimeoutExpired:
        # Matar só o cmd.exe do shim deixaria o node vivo, editando arquivos e segurando o pipe.
        if os.name == "nt":
            subprocess.run(["taskkill", "/T", "/F", "/PID", str(p.pid)], capture_output=True)
        else:
            os.killpg(p.pid, signal.SIGKILL)
        p.communicate()
        raise
    out, err, tokens = tokens_of(spec, out.strip(), err.strip())
    return p.returncode, out.strip(), err.strip(), tokens


def classify(task):
    orch = CONFIG["orchestrator"]
    rubric = (ROOT / "rubrica.md").read_text(encoding="utf-8")
    emit("classify_start")
    t = time.time()
    try:
        # cwd=ROOT: fora do projeto o classificador não carrega GEMINI.md nem sai lendo arquivos (tokens à toa).
        rc, out, err, tokens = run_cli(orch["warrior"], orch["args"], rubric + task, ROOT,
                                       CONFIG["classify_timeout_seconds"])
    except (subprocess.TimeoutExpired, FileNotFoundError) as e:
        rc, out, err, tokens = -1, "", str(e), None
    level = parse_level(out)
    if level is None:
        emit("classify_failed", rc=rc, output=out[-1000:], error=err[-1000:])
        level = 5  # na dúvida, meio da escala; o escalonamento sobe se precisar
    emit("classified", level=level, raw=out[-500:], ms=int((time.time() - t) * 1000), tokens=tokens)
    return level


def solve(task, cwd, level=None):
    global RUN
    RUN = uuid.uuid4().hex[:8]
    emit("task", task=task[:2000], cwd=str(cwd))
    if level is None:
        level = classify(task)
    handoff, attempt, spent, t0 = "", 0, 0, time.time()
    while True:
        attempt += 1
        tier, agent = agent_for(level)
        who = dict(attempt=attempt, level=level, tier=tier["name"], warrior=tier["warrior"], agent=agent["name"])
        emit("dispatch", **who)
        print(f"[{tier['name']} {level} / {agent['name']}] trabalhando...", file=sys.stderr)
        t = time.time()
        try:
            rc, out, err, tokens = run_cli(tier["warrior"], agent["args"], WORKER_RULE + task + handoff, cwd,
                                           CONFIG["timeout_seconds"])
            status = status_of(rc, out, err)
        except subprocess.TimeoutExpired as e:
            rc, out, err, tokens, status = -1, "", str(e), None, "timeout"
        except FileNotFoundError as e:
            rc, out, err, tokens, status = -1, "", str(e), None, "missing"
        emit("result", status=status, ok=status == "ok", rc=rc, ms=int((time.time() - t) * 1000), tokens=tokens,
             output=out[-2000:], error=err[-1000:], **who)
        spent += tokens or 0
        infra = status in ("quota", "auth", "missing")
        reason = (out or err)[-500:]
        if status == "ok" or next_level(level, infra) > 9:
            emit("run_end", status=status, attempts=attempt, final_level=level, tokens=spent,
                 answer=(out if status == "ok" else reason)[-4000:],
                 ms=int((time.time() - t0) * 1000))
            return (0, out) if status == "ok" else (1, reason)
        print(f"  {status}: indo para a próxima IA ({reason[:200]})", file=sys.stderr)
        if not infra:
            # Só o motivo, não a saída inteira: a próxima IA não refaz o diagnóstico nem paga pelo texto todo.
            handoff = f"\n\nA tentativa anterior ({agent['name']}) não resolveu. Motivo: {reason}"
        level = next_level(level, infra)


def doctor():
    """Diz o que falta instalar ou logar, IA por IA."""
    ok = True
    for name, spec in CONFIG["warriors"].items():
        exe = shutil.which(spec["cmd"][0])
        if not exe:
            ok = False
            print(f"[X] {name}: '{spec['cmd'][0]}' não encontrado. Instale: {spec['install']}")
            continue
        try:
            p = subprocess.run([exe, *spec["check"][1:]], capture_output=True, text=True, encoding="utf-8",
                               errors="replace", env=clean_env(), timeout=60)
            text, rc = " ".join((p.stdout + " " + p.stderr).split()), p.returncode
        except subprocess.TimeoutExpired:
            text, rc = "sem resposta em 60s", -1
        bad = rc != 0 or re.search(spec.get("bad", r"$^"), text)
        ok = ok and not bad
        print(f"[{'X' if bad else 'OK'}] {name}: {text[:110]}")
        if bad:
            print(f"     faça login: {spec['login']}")
    print("\nTudo pronto." if ok else "\nCorrija os itens [X] e rode de novo: python neural.py --doctor")
    return 0 if ok else 1


class View(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def do_GET(self):
        if self.path != "/events":
            name, kind = {"/": ("view.html", "text/html"), "/config.json": ("config.json", "application/json")
                          }.get(self.path, (None, "text/plain"))
            page = (ROOT / name).read_bytes().replace(b"__NEURAL_TOKEN__", TOKEN.encode()) if name else None
            self.send_response(200 if page else 404)
            self.send_header("Content-Type", kind + "; charset=utf-8")
            self.end_headers()
            self.wfile.write(page or b"404")
            return
        # Server-Sent Events: manda o events.jsonl inteiro e depois segue o arquivo, como um tail -f.
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Cache-Control", "no-cache")
        self.end_headers()
        pos = 0
        try:
            while True:
                size = EVENTS.stat().st_size if EVENTS.exists() else 0
                if size < pos:
                    pos = 0  # arquivo apagado/recriado
                if size > pos:
                    with EVENTS.open("rb") as f:
                        f.seek(pos)
                        chunk = f.read()
                    chunk = chunk[:chunk.rfind(b"\n") + 1]  # só linhas completas
                    pos += len(chunk)
                    for line in chunk.splitlines():
                        self.wfile.write(b"data: " + line + b"\n\n")
                else:
                    self.wfile.write(b": ping\n\n")
                self.wfile.flush()
                time.sleep(0.3)
        except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError):
            pass


    def reply(self, code, data):
        body = json.dumps(data, ensure_ascii=False).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        host = self.headers.get("Host", "").rsplit(":", 1)[0]
        if self.path != "/task" or self.headers.get("X-Neural-Token") != TOKEN or host not in ("127.0.0.1", "localhost"):
            return self.reply(403, {"error": "proibido"})
        try:
            data = json.loads(self.rfile.read(int(self.headers.get("Content-Length") or 0)) or b"{}")
            task, cwd, level = str(data.get("task", "")).strip(), str(data.get("cwd") or os.getcwd()), data.get("level")
            level = int(level) if level else None
        except (ValueError, TypeError):
            return self.reply(400, {"error": "JSON inválido"})
        if not task or not Path(cwd).is_dir() or (level is not None and not 1 <= level <= 9):
            return self.reply(400, {"error": "informe a tarefa e uma pasta de projeto que exista"})
        if not BUSY.acquire(blocking=False):
            return self.reply(409, {"error": "o cérebro já está trabalhando em outra tarefa"})

        def work():
            try:
                solve(task, cwd, level)
            finally:
                BUSY.release()
        threading.Thread(target=work, daemon=True).start()
        return self.reply(202, {"ok": True})


def serve(port):
    # Só localhost: o events.jsonl tem o texto das suas tarefas.
    httpd = ThreadingHTTPServer(("127.0.0.1", port), View)
    httpd.daemon_threads = True
    print(f"Live view em http://127.0.0.1:{port}  (Ctrl+C para sair)")
    try:
        httpd.serve_forever()
    except KeyboardInterrupt:
        pass


def main():
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8", errors="replace")  # cp1252 quebraria com emoji na resposta
    ap = argparse.ArgumentParser(description="Orquestrador Neural (Anjo/Arcanjo/Serafim)")
    ap.add_argument("task", nargs="?", help="a tarefa, em texto")
    ap.add_argument("--cwd", default=os.getcwd(), help="projeto onde os agentes vão trabalhar (padrão: pasta atual)")
    ap.add_argument("--level", type=int, choices=range(1, 10), help="pula a classificação")
    ap.add_argument("--doctor", action="store_true", help="confere se as 3 IAs estão instaladas e logadas")
    ap.add_argument("--serve", action="store_true", help="abre a live view 3D no navegador")
    ap.add_argument("--port", type=int, default=8765)
    a = ap.parse_args()
    if a.doctor:
        sys.exit(doctor())
    if a.serve:
        return serve(a.port)
    if not a.task:
        ap.error("informe a tarefa, ou use --doctor / --serve")
    code, out = solve(a.task, a.cwd, a.level)
    print(out)
    sys.exit(code)


if __name__ == "__main__":
    main()
