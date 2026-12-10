"""Neural: Gemini (Anjo) -> ChatGPT (Arcanjo) -> Claude (Serafim), via os CLIs logados nas assinaturas. Sem API."""
import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).parent
CONFIG = json.loads((ROOT / "config.json").read_text(encoding="utf-8"))
EVENTS = ROOT / "events.jsonl"  # feed para a futura live view 3D
# Com uma chave de API no ambiente os CLIs cobram por API em vez de usar o plano pago.
# CLAUDE*/ANTHROPIC*: se rodar de dentro de uma sessão Claude Code, o filho herdaria a sessão/proxy dela.
STRIP_PREFIX = ("CLAUDE", "ANTHROPIC", "OPENAI_API_KEY", "CODEX_API_KEY", "GEMINI_API_KEY", "GOOGLE_API_KEY")
WORKER_RULE = ("Você faz parte de uma equipe de IAs. Se a tarefa estiver além da sua capacidade, "
               "responda apenas com uma linha começando por 'ESCALAR:' seguida do motivo.\n\nTAREFA:\n")


def emit(kind, **data):
    with EVENTS.open("a", encoding="utf-8") as f:
        f.write(json.dumps({"ts": time.time(), "type": kind, **data}, ensure_ascii=False) + "\n")


def agent_for(level):
    tier = CONFIG["tiers"][(level - 1) // 3]
    return tier, tier["agents"][(level - 1) % 3]


def parse_level(text):
    m = re.search(r'"level"\s*:\s*"?(\d)', text)
    return int(m.group(1)) if m and 1 <= int(m.group(1)) <= 9 else None


def needs_escalation(rc, out):
    return rc != 0 or out.lstrip().upper().startswith("ESCALAR")


def run_cli(warrior, args, prompt, cwd):
    cmd = CONFIG["warriors"][warrior]["cmd"]
    exe = shutil.which(cmd[0])
    if not exe:
        raise FileNotFoundError(f"CLI '{cmd[0]}' não está no PATH (instale e faça login, veja README.md)")
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith(STRIP_PREFIX)}
    # O prompt vai pelo stdin: nada de escaping de aspas no cmd.exe dos shims .cmd do npm.
    p = subprocess.run([exe, *cmd[1:], *args], input=prompt, capture_output=True, text=True,
                       encoding="utf-8", errors="replace", cwd=cwd, env=env, timeout=CONFIG["timeout_seconds"])
    return p.returncode, p.stdout.strip(), p.stderr.strip()


def classify(task, cwd):
    orch = CONFIG["orchestrator"]
    rubric = (ROOT / "rubrica.md").read_text(encoding="utf-8")
    rc, out, err = run_cli(orch["warrior"], orch["args"], rubric + task, cwd)
    level = parse_level(out)
    if level is None:
        emit("classify_failed", rc=rc, output=out[-2000:], error=err[-2000:])
        level = 5  # na dúvida, meio da escala; o escalonamento sobe se precisar
    emit("classified", level=level, raw=out[-2000:])
    return level


def solve(task, cwd, level=None):
    emit("task", task=task, cwd=cwd)
    level = level or classify(task, cwd)
    while True:
        tier, agent = agent_for(level)
        who = dict(level=level, tier=tier["name"], warrior=tier["warrior"], agent=agent["name"])
        emit("dispatch", **who)
        print(f"[{tier['name']} {level} / {agent['name']}] trabalhando...", file=sys.stderr)
        try:
            rc, out, err = run_cli(tier["warrior"], agent["args"], WORKER_RULE + task, cwd)
        except (subprocess.TimeoutExpired, FileNotFoundError) as e:
            rc, out, err = -1, "", str(e)
        ok = not needs_escalation(rc, out)
        emit("result", ok=ok, rc=rc, output=out[-4000:], error=err[-2000:], **who)
        if ok:
            return 0, out
        if level == 9:
            return 1, out or err
        print(f"  escalando ({err[-300:] or out[:300]})", file=sys.stderr)
        level += 1


def main():
    ap = argparse.ArgumentParser(description="Orquestrador Neural (Anjo/Arcanjo/Serafim)")
    ap.add_argument("task", help="a tarefa, em texto")
    ap.add_argument("--cwd", default=os.getcwd(), help="projeto onde os agentes vão trabalhar")
    ap.add_argument("--level", type=int, choices=range(1, 10), help="pula a classificação")
    a = ap.parse_args()
    code, out = solve(a.task, a.cwd, a.level)
    print(out)
    sys.exit(code)


if __name__ == "__main__":
    main()
