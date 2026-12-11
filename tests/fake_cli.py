"""Fake AI CLI. argv: <tag> <worker_behavior> <classifier_behavior> [ignored real-CLI args...]
Behavior: reply:TEXT | fail[:STDERR] | sleep | spawn (grandchild holds the pipe, like node under a .cmd shim).
Role = worker if stdin starts with WORKER_RULE, else classifier.
If FAKE_LOG is set, appends a JSON line with the received stdin, cwd, args and env."""
import json
import os
import sys
import time

sys.stdin.reconfigure(encoding="utf-8")  # parent sends utf-8
sys.stdout.reconfigure(encoding="utf-8")
tag, worker, classifier = sys.argv[1:4]
prompt = sys.stdin.read() or (sys.argv[4] if len(sys.argv) > 4 else "")  # {prompt} via argumento
role = "worker" if "Você faz parte" in prompt else "classifier"
if os.environ.get("FAKE_LOG"):
    # um arquivo por chamada: chamadas em paralelo não misturam linhas
    with open(f"{os.environ['FAKE_LOG']}.{time.time_ns()}.{os.getpid()}", "w", encoding="utf-8") as f:
        f.write(json.dumps({"tag": tag, "role": role, "args": sys.argv[4:], "cwd": os.getcwd(),
                            "stdin": prompt, "env": dict(os.environ)}) + "\n")
beh = worker if role == "worker" else classifier
if beh.startswith("fail"):
    print(beh[5:] or "boom", file=sys.stderr)
    sys.exit(3)
if beh == "spawn":
    import subprocess
    subprocess.Popen([sys.executable, "-c", "import time; time.sleep(30)"])  # inherits stdout/stderr
if beh in ("sleep", "spawn"):
    time.sleep(30)
if beh == "spawnwrite":  # a IA cria um arquivo na pasta do projeto
    open("feito.txt", "w", encoding="utf-8").write("ok")
    beh = "reply:feito"
if beh == "sleep1":
    time.sleep(1)
    beh = "reply:feito"
print(beh[len("reply:"):])
