"""Neural: Gemini (Anjo) -> ChatGPT (Arcanjo) -> Claude (Serafim), via os CLIs logados nas assinaturas. Sem API."""
import argparse
import hashlib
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
import urllib.request
import uuid
from concurrent.futures import ThreadPoolExecutor
from collections import Counter, defaultdict
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).parent
LOCAL = ROOT / "config.local.json"  # o que você muda pela página; fica fora do git
STATE = ROOT / "state.json"  # cache de classificação e IAs pausadas por cota
SKILLS = ROOT / "skills"
EVENTS = ROOT / "events.jsonl"  # feed da live view; contém o texto das tarefas, não publique


def load_config():
    cfg = json.loads((ROOT / "config.json").read_text(encoding="utf-8"))
    if LOCAL.exists():
        cfg.update(json.loads(LOCAL.read_text(encoding="utf-8")))  # chave de topo do local substitui a padrão
    return cfg


CONFIG = load_config()
# Variáveis que fariam um CLI cobrar por API/Vertex/proxy em vez do plano, ou herdar uma sessão Claude Code mãe.
STRIP = re.compile(r"^(CLAUDE|ANTHROPIC_|OPENAI_|GOOGLE_GENAI_|GOOGLE_CLOUD_|"
                   r"(CODEX_API_KEY|GEMINI_API_KEY|GOOGLE_API_KEY|GOOGLE_APPLICATION_CREDENTIALS)$)", re.I)
KEEP = {"CLAUDE_CONFIG_DIR", "CLAUDE_CODE_GIT_BASH_PATH", "CLAUDE_CODE_OAUTH_TOKEN"}  # o token OAuth é do plano
# Falhas de infraestrutura: não são culpa da tarefa, então não viram "motivo" para a próxima IA.
INFRA = [("quota", r"usage limit|rate.?limit|\b429\b|RESOURCE_EXHAUSTED|quota|credit balance"),
         ("auth", r"auth method|not logged in|log ?in again|/login|\b401\b|unauthori[sz]ed")]
WORKER_RULE = ("Você faz parte de uma equipe de IAs. Se a tarefa estiver além da sua capacidade, "
               "responda apenas com uma linha começando por 'ESCALAR:' seguida do motivo. "
               "Responda no idioma em que a tarefa foi escrita.\n\nTAREFA:\n")
_ctx = threading.local()  # cada thread tem a própria execução (multitarefa)
LOCK = threading.Lock()  # protege events.jsonl e state.json entre execuções paralelas
# A página do chat recebe este token; outro site aberto no navegador não consegue lê-lo para mandar tarefas.
TOKEN = secrets.token_urlsafe(16)
SLOTS = threading.BoundedSemaphore(CONFIG.get("max_parallel", 3))  # execuções simultâneas


def clean_env():
    return {k: v for k, v in os.environ.items() if k.upper() in KEEP or not STRIP.match(k)}


def emit(kind, **data):
    line = json.dumps({"v": 1, "ts": time.time(), "run": getattr(_ctx, "run", ""), "type": kind, **data},
                      ensure_ascii=False) + "\n"
    with LOCK, EVENTS.open("a", encoding="utf-8") as f:
        f.write(line)


def load_state():
    try:
        return json.loads(STATE.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}


def update_state(fn):
    """Lê, altera e grava o state.json sob trava (execuções paralelas)."""
    with LOCK:
        st = load_state()
        fn(st)
        STATE.write_text(json.dumps(st, ensure_ascii=False), encoding="utf-8")


def task_key(task):
    return hashlib.sha1(" ".join(task.lower().split()).encode()).hexdigest()[:16]


def skill_text(name):
    """Corpo do SKILL.md sem o cabeçalho YAML."""
    text = (SKILLS / name / "SKILL.md").read_text(encoding="utf-8")
    m = re.match(r"\A---\r?\n.*?\r?\n---\r?\n", text, re.S)
    return text[m.end():].strip() if m else text.strip()


def skills_block():
    names = [n for n in CONFIG.get("skills", []) if (SKILLS / n / "SKILL.md").exists()]
    if not names:
        return ""
    return "REGRAS DA EQUIPE:\n" + "\n\n".join(skill_text(n) for n in names) + "\n\n"


def project_map(task, cwd):
    """Se o projeto tem um grafo do graphify, entrega só o trecho relevante: o agente explora menos (menos tokens)."""
    exe, limit = shutil.which("graphify"), CONFIG.get("graphify_max_chars", 2000)
    if not (CONFIG.get("graphify", True) and exe and limit and (Path(cwd) / "graphify-out").is_dir()):
        return ""
    try:
        p = subprocess.run([exe, "query", task[:500]], cwd=cwd, capture_output=True, text=True, encoding="utf-8",
                           errors="replace", timeout=60, env=clean_env())
    except subprocess.TimeoutExpired:
        return ""
    found = p.stdout.strip()[:limit] if p.returncode == 0 else ""
    emit("context", source="graphify", chars=len(found))
    return f"MAPA DO PROJETO (graphify, trecho relevante):\n{found}\n\n" if found else ""


def agent_for(level):
    tier = CONFIG["tiers"][(level - 1) // 3]
    return tier, tier["agents"][(level - 1) % 3]


def parse_level(text):
    m = re.search(r'"level"\s*:\s*"?(\d+)', text)
    return int(m.group(1)) if m and 1 <= int(m.group(1)) <= 9 else None


def next_level(level, infra=False):
    """Próxima IA no mesmo subnível (Neon -> Astra -> Opus). No Claude, a última chance é o Opus."""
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
    st, key = load_state(), task_key(task)
    hit = st.get("classify_cache", {}).get(key) if CONFIG.get("cache_classification", True) else None
    if hit:  # mesma tarefa já classificada: economiza a chamada inteira (~10 mil tokens no agy)
        emit("classified", level=hit, raw="(cache)", ms=int((time.time() - t) * 1000), tokens=0, cached=True)
        return hit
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
    else:
        def remember(s):
            cache = s.setdefault("classify_cache", {})
            cache[key] = level
            if len(cache) > 500:
                cache.pop(next(iter(cache)))
        update_state(remember)
    emit("classified", level=level, raw=out[-500:], ms=int((time.time() - t) * 1000), tokens=tokens)
    return level


def solve(task, cwd, level=None, parent=None):
    with SLOTS:  # no máximo max_parallel execuções ao mesmo tempo; as outras esperam na fila
        _ctx.run = uuid.uuid4().hex[:8]
        return _solve(task, cwd, level, parent)


def _solve(task, cwd, level, parent):
    emit("task", task=task[:2000], cwd=str(cwd), parent=parent)
    if level is None:
        level = classify(task)
    handoff, attempt, spent, t0 = "", 0, 0, time.time()
    context = project_map(task, cwd)
    while True:
        attempt += 1
        tier, agent = agent_for(level)
        who = dict(attempt=attempt, level=level, tier=tier["name"], warrior=tier["warrior"], agent=agent["name"])
        until = load_state().get("cooldown", {}).get(tier["warrior"], 0)
        if until > time.time():  # IA sem cota: pula sem gastar uma chamada que vai falhar
            emit("skip", until=until, **who)
            print(f"  {agent['name']}: cota em pausa até {time.strftime('%H:%M', time.localtime(until))}", file=sys.stderr)
            if next_level(level, True) > 9:
                emit("run_end", status="quota", attempts=attempt, final_level=level, tokens=spent,
                     answer="Todas as IAs restantes estão sem cota no momento.", ms=int((time.time() - t0) * 1000))
                return 1, "Todas as IAs restantes estão sem cota no momento."
            level = next_level(level, True)
            continue
        emit("dispatch", **who)
        print(f"[{tier['name']} {level} / {agent['name']}] trabalhando...", file=sys.stderr)
        t = time.time()
        try:
            rc, out, err, tokens = run_cli(tier["warrior"], agent["args"], skills_block() + context + WORKER_RULE + task + handoff,
                                           cwd,
                                           CONFIG["timeout_seconds"])
            status = status_of(rc, out, err)
        except subprocess.TimeoutExpired as e:
            rc, out, err, tokens, status = -1, "", str(e), None, "timeout"
        except FileNotFoundError as e:
            rc, out, err, tokens, status = -1, "", str(e), None, "missing"
        emit("result", status=status, ok=status == "ok", rc=rc, ms=int((time.time() - t) * 1000), tokens=tokens,
             output=out[-2000:], error=err[-1000:], **who)
        spent += tokens or 0
        if status == "quota":
            pause = time.time() + 60 * CONFIG.get("quota_cooldown_minutes", 30)
            update_state(lambda s: s.setdefault("cooldown", {}).__setitem__(tier["warrior"], pause))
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


PLAN_RULE = ("Divida a TAREFA em no máximo {n} subtarefas INDEPENDENTES, que possam rodar em paralelo sem "
             "mexer nos mesmos arquivos. Cada subtarefa deve ser autocontida. Se não fizer sentido dividir, "
             "devolva só a tarefa original. Responda SOMENTE com JSON em uma linha: "
             '{{"subtasks": ["...", "..."]}}' + "\n\nTAREFA:\n")


def parse_subtasks(text, n):
    m = re.search(r"\{.*\}", text, re.S)
    try:
        subs = json.loads(m.group())["subtasks"] if m else []
    except (ValueError, KeyError, TypeError):
        subs = []
    return [str(t).strip() for t in subs if str(t).strip()][:n] if isinstance(subs, list) else []


def solve_many(tasks, cwd, parent=None, levels=None):
    """Várias tarefas ao mesmo tempo, cada uma classificada (ou no nível dado) e roteada para a sua IA."""
    with ThreadPoolExecutor(max(1, len(tasks))) as ex:
        return list(ex.map(lambda t, lv: solve(t, cwd, lv, parent), tasks, levels or [None] * len(tasks)))


def check_strategies(strategies, chosen):
    """Valida modelos de orquestração customizados antes de gravar: um erro aqui quebraria a execução depois."""
    ok_level = lambda v: v == "auto" or (type(v) is int and 1 <= v <= 9)  # noqa: E731
    for name, s in strategies.items():
        steps = s.get("steps") if isinstance(s, dict) else None
        if not (isinstance(steps, list) and steps and all(
                isinstance(st, dict) and ok_level(st.get("level", "auto")) and isinstance(st.get("role", ""), str)
                and ("levels" not in st or (isinstance(st["levels"], list) and st["levels"]
                                            and all(ok_level(v) for v in st["levels"]))) for st in steps)):
            raise ValueError(f"modelo de orquestração inválido: {name}")
    if chosen not in strategies:
        raise ValueError(f"modelo de orquestração não existe: {chosen}")


def solve_strategy(task, cwd, level=None, name=None):
    """Roda um modelo de orquestração do config: etapas em sequência, cada uma recebe o resultado da anterior."""
    name = name or CONFIG.get("strategy") or "hierarquia"
    steps = CONFIG.get("strategies", {}).get(name, {}).get("steps") or [{}]
    lv_of = lambda v: v if type(v) is int else None  # noqa: E731  ("auto" = o orquestrador classifica)
    first = steps[0]
    if len(steps) == 1 and not first.get("role") and "levels" not in first:
        return solve(task, cwd, level or lv_of(first.get("level")))
    _ctx.run = parent = uuid.uuid4().hex[:8]
    emit("plan_start", task=task[:2000], cwd=str(cwd), strategy=name)
    emit("planned", subtasks=[s.get("name") or f"Etapa {i}" for i, s in enumerate(steps, 1)], strategy=name, tokens=0)
    prev, code = "", 0
    for i, s in enumerate(steps):
        prompt = task if not (s.get("role") or prev) else (
            (s.get("role", "") + "\n\n") + "TAREFA ORIGINAL:\n" + task
            + (f"\n\nRESULTADO DA ETAPA ANTERIOR:\n{prev[-3000:]}" if prev else ""))
        if "levels" in s:  # várias IAs na mesma etapa, em paralelo; basta uma dar certo
            results = solve_many([prompt] * len(s["levels"]), cwd, parent, [lv_of(v) for v in s["levels"]])
            code = min(c for c, _ in results)
            prev = "\n\n".join(f"[Proposta {j}]\n{o}" for j, (_, o) in enumerate(results, 1))
        else:
            code, prev = solve(prompt, cwd, lv_of(s.get("level")) or (level if i == 0 else None), parent)
        _ctx.run = parent
        if code:
            break
    emit("plan_end", status="ok" if code == 0 else "partial", subtasks=len(steps), answer=prev[-6000:])
    return code, prev


def solve_plan(task, cwd):
    """O orquestrador quebra a tarefa em subtarefas independentes e o cérebro roda todas em paralelo."""
    _ctx.run = uuid.uuid4().hex[:8]
    parent, n, orch = _ctx.run, CONFIG.get("plan_max_subtasks", 4), CONFIG["orchestrator"]
    emit("plan_start", task=task[:2000], cwd=str(cwd))
    t = time.time()
    try:
        _, out, _, tokens = run_cli(orch["warrior"], orch["args"], PLAN_RULE.format(n=n) + task, ROOT,
                                    CONFIG["classify_timeout_seconds"])
    except (subprocess.TimeoutExpired, FileNotFoundError):
        out, tokens = "", None
    subs = parse_subtasks(out, n) or [task]
    emit("planned", subtasks=subs, tokens=tokens, ms=int((time.time() - t) * 1000))
    results = solve_many(subs, cwd, parent)
    _ctx.run = parent
    ok = all(code == 0 for code, _ in results)
    answer = "\n\n".join(f"[{i}] {sub}\n{res}" for i, (sub, (_, res)) in enumerate(zip(subs, results), 1))
    emit("plan_end", status="ok" if ok else "partial", subtasks=len(subs), answer=answer[-6000:])
    return (0 if ok else 1), answer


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
        shown = re.sub(r"[\w.+-]+@[\w-]+\.[\w.]+", "<e-mail>", text)  # não vaza a conta em print de tela ou issue
        print(f"[{'X' if bad else 'OK'}] {name}: {shown[:110]}")
        if bad:
            print(f"     faça login: {spec['login']}")
    print("\nTudo pronto." if ok else "\nCorrija os itens [X] e rode de novo: python neural.py --doctor")
    return 0 if ok else 1


def read_events():
    if not EVENTS.exists():
        return []
    out = []
    for line in EVENTS.read_text(encoding="utf-8", errors="replace").splitlines():
        try:
            out.append(json.loads(line))
        except ValueError:
            pass  # linha cortada por uma escrita em andamento
    return out


def stats():
    """Central de estatísticas: uso, gasto e economia de tokens, a partir do events.jsonl."""
    ev = read_events()
    tok, calls, ok_calls, ms = Counter(), Counter(), Counter(), Counter()
    levels, statuses, days = Counter(), Counter(), defaultdict(int)
    runs = [e for e in ev if e["type"] == "run_end"]
    cls = [e for e in ev if e["type"] == "classified"]
    for e in ev:
        if e["type"] == "result":
            w = e["warrior"]
            calls[w] += 1
            ok_calls[w] += e["status"] == "ok"
            tok[w] += e.get("tokens") or 0
            ms[w] += e.get("ms") or 0
            statuses[e["status"]] += 1
            days[time.strftime("%Y-%m-%d", time.localtime(e["ts"]))] += e.get("tokens") or 0
    paid = [e.get("tokens") or 0 for e in cls if not e.get("cached")]
    avg_cls = sum(paid) / len(paid) if paid else 0
    hits = sum(1 for e in cls if e.get("cached"))
    skips = [e for e in ev if e["type"] == "skip"]
    per_call = {w: tok[w] / calls[w] if calls[w] else 0 for w in calls}
    saved_skip = sum(per_call.get(e["warrior"], 0) for e in skips)
    for e in cls:
        levels[e["level"]] += 1
    total = sum(tok.values()) + sum(paid)
    return {
        "runs": len(runs), "ok": sum(r["status"] == "ok" for r in runs),
        "avg_attempts": round(sum(r["attempts"] for r in runs) / len(runs), 2) if runs else 0,
        "tokens_total": total, "tokens_orchestrator": sum(paid),
        "warriors": {w: {"tokens": tok[w], "calls": calls[w], "ok": ok_calls[w],
                         "avg_ms": int(ms[w] / calls[w]) if calls[w] else 0} for w in CONFIG["warriors"]},
        "levels": {str(n): levels[n] for n in range(1, 10)},
        "statuses": dict(statuses),
        "saved": {"classify_cache_hits": hits, "classify_cache_tokens": int(hits * avg_cls),
                  "quota_skips": len(skips), "quota_skip_tokens": int(saved_skip),
                  "tokens": int(hits * avg_cls + saved_skip)},
        "days": dict(sorted(days.items())[-14:]),
    }


def list_skills():
    hub = json.loads((SKILLS / "hub.json").read_text(encoding="utf-8")) if (SKILLS / "hub.json").exists() else []
    installed = []
    for f in sorted(SKILLS.glob("*/SKILL.md")):
        body = skill_text(f.parent.name)
        installed.append({"name": f.parent.name, "chars": len(body), "tokens": len(body) // 4,
                          "enabled": f.parent.name in CONFIG.get("skills", []), "preview": body[:400]})
    return {"installed": installed, "hub": hub}


def save_config(data):
    """Grava no config.local.json só chaves que existem no padrão e com o mesmo tipo."""
    base = json.loads((ROOT / "config.json").read_text(encoding="utf-8"))
    local = json.loads(LOCAL.read_text(encoding="utf-8")) if LOCAL.exists() else {}
    for k, v in data.items():
        if k not in base or type(v) is not type(base[k]):
            raise ValueError(f"configuração inválida: {k}")
    if "strategies" in data or "strategy" in data:
        check_strategies(data.get("strategies", CONFIG.get("strategies", {})), data.get("strategy", CONFIG.get("strategy")))
    local.update(data)
    LOCAL.write_text(json.dumps(local, ensure_ascii=False, indent=2), encoding="utf-8")
    CONFIG.clear()
    CONFIG.update(load_config())
    return {"ok": True, "config": CONFIG}


def install_skill(name, url):
    """Baixa um SKILL.md do GitHub (só https do github) para skills/<nome>/. Instala desligada."""
    if not re.fullmatch(r"[a-z0-9][a-z0-9-]{0,40}", name):
        raise ValueError("nome de skill inválido (use a-z, 0-9 e -)")
    url = re.sub(r"^https://github\.com/([^/]+/[^/]+)/blob/", r"https://raw.githubusercontent.com/\1/", url)
    if not url.startswith("https://raw.githubusercontent.com/"):
        raise ValueError("use uma URL do GitHub (github.com/.../blob/... ou raw.githubusercontent.com)")
    with urllib.request.urlopen(url, timeout=20) as r:
        body = r.read(200_001)
    if len(body) > 200_000:
        raise ValueError("arquivo grande demais para virar skill")
    (SKILLS / name).mkdir(parents=True, exist_ok=True)
    (SKILLS / name / "SKILL.md").write_bytes(body)
    return {"ok": True, "installed": name, "tokens": len(skill_text(name)) // 4}


class View(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def do_GET(self):
        if self.path in ("/stats", "/skills", "/config"):
            return self.reply(200, {"/stats": stats, "/skills": list_skills, "/config": lambda: CONFIG}[self.path]())
        if self.path != "/events":
            name, kind = {"/": ("view.html", "text/html")}.get(self.path, (None, "text/plain"))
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
        if self.headers.get("X-Neural-Token") != TOKEN or host not in ("127.0.0.1", "localhost"):
            return self.reply(403, {"error": "proibido"})
        try:
            data = json.loads(self.rfile.read(int(self.headers.get("Content-Length") or 0)) or b"{}")
        except ValueError:
            return self.reply(400, {"error": "JSON inválido"})
        try:
            if self.path == "/config":
                return self.reply(200, save_config(data))
            if self.path == "/skills/install":
                return self.reply(200, install_skill(str(data.get("name", "")), str(data.get("url", ""))))
        except ValueError as e:
            return self.reply(400, {"error": str(e)})
        if self.path != "/task":
            return self.reply(404, {"error": "rota desconhecida"})
        try:
            task, cwd, level = str(data.get("task", "")).strip(), str(data.get("cwd") or os.getcwd()), data.get("level")
            level = int(level) if level else None
        except (ValueError, TypeError):
            return self.reply(400, {"error": "JSON inválido"})
        strategy = data.get("strategy") or None
        if strategy is not None and strategy not in CONFIG.get("strategies", {}):
            return self.reply(400, {"error": "modelo de orquestração desconhecido"})
        if not task or not Path(cwd).is_dir() or (level is not None and not 1 <= level <= 9):
            return self.reply(400, {"error": "informe a tarefa e uma pasta de projeto que exista"})
        mode = data.get("mode", "single")
        if mode == "plan":
            work = lambda: solve_plan(task, cwd)  # noqa: E731
        elif mode == "multi":
            tasks = [t.strip() for t in task.splitlines() if t.strip()]
            work = lambda: solve_many(tasks, cwd)  # noqa: E731
        else:
            work = lambda: solve_strategy(task, cwd, level, strategy)  # noqa: E731
        # Várias tarefas podem chegar ao mesmo tempo: o SLOTS limita quantas rodam juntas, o resto espera na fila.
        threading.Thread(target=work, daemon=True).start()
        return self.reply(202, {"ok": True, "mode": mode})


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
    ap.add_argument("tasks", nargs="*", help="a tarefa; várias tarefas rodam em paralelo")
    ap.add_argument("--cwd", default=os.getcwd(), help="projeto onde os agentes vão trabalhar (padrão: pasta atual)")
    ap.add_argument("--level", type=int, choices=range(1, 10), help="pula a classificação")
    ap.add_argument("--strategy", choices=sorted(CONFIG.get("strategies", {})),
                    help="modelo de orquestração (padrão: o do config)")
    ap.add_argument("--plan", action="store_true", help="o orquestrador divide a tarefa e roda as partes em paralelo")
    ap.add_argument("--doctor", action="store_true", help="confere se as 3 IAs estão instaladas e logadas")
    ap.add_argument("--stats", action="store_true", help="uso, gasto e economia de tokens")
    ap.add_argument("--serve", action="store_true", help="abre a live view 3D no navegador")
    ap.add_argument("--port", type=int, default=8765)
    a = ap.parse_args()
    if a.doctor:
        sys.exit(doctor())
    if a.stats:
        return print(json.dumps(stats(), ensure_ascii=False, indent=2))
    if a.serve:
        return serve(a.port)
    if not a.tasks:
        ap.error("informe a tarefa, ou use --doctor / --stats / --serve")
    if a.plan:
        code, out = solve_plan(" ".join(a.tasks), a.cwd)
    elif len(a.tasks) > 1:
        results = solve_many(a.tasks, a.cwd)
        code, out = max(c for c, _ in results), "\n\n".join(f"[{i}] {o}" for i, (_, o) in enumerate(results, 1))
    else:
        code, out = solve_strategy(a.tasks[0], a.cwd, a.level, a.strategy)
    print(out)
    sys.exit(code)


if __name__ == "__main__":
    main()
