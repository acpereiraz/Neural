import contextlib
import copy
import io
import json
import os
import sys
import tempfile
import threading
import subprocess
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import neural

FAKE = str(Path(__file__).resolve().parent / "fake_cli.py")
OK = "reply:feito"
ESC = "reply:ESCALAR: motivo-xyz"


def lvl(n):
    return f'reply:{{"level": {n}}}'


class E2E(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.addCleanup(__import__("shutil").rmtree, self.tmp, True)
        self.events, self.log, self.proj = self.tmp / "events.jsonl", self.tmp / "log.jsonl", self.tmp / "proj"
        self.proj.mkdir()
        self.cfg = copy.deepcopy(neural.CONFIG)
        self.cfg["timeout_seconds"] = 20
        self.cfg.update(graphify=False, skills=[])
        for p in (mock.patch.object(neural, "CONFIG", self.cfg), mock.patch.object(neural, "EVENTS", self.events), mock.patch.object(neural, "DB", self.tmp / "neural.db"), mock.patch.object(neural, "SHADOW", self.tmp / "shadow"),
                  mock.patch.object(neural, "STATE", self.tmp / "state.json"),
                  mock.patch.dict(os.environ, {"FAKE_LOG": str(self.log)})):
            p.start()
            self.addCleanup(p.stop)

    def setup_fakes(self, gemini=(OK, lvl(5)), chatgpt=(OK, OK), claude=(OK, OK)):
        for name, (worker, classifier) in dict(gemini=gemini, chatgpt=chatgpt, claude=claude).items():
            self.cfg["warriors"][name] = {"cmd": [sys.executable, FAKE, name, worker, classifier]}  # fala texto

    def run_solve(self, task="tarefa", level=None):
        with contextlib.redirect_stderr(io.StringIO()):
            return neural.solve(task, str(self.proj), level)

    def evs(self, kind=None):
        rows = neural.read_events()
        return [r for r in rows if kind is None or r["type"] == kind]

    def calls(self, role=None):
        files = sorted(self.log.parent.glob(self.log.name + ".*"), key=lambda p: int(p.name.split(".")[-2]))
        rows = [json.loads(p.read_text(encoding="utf-8")) for p in files]
        return [r for r in rows if role is None or r["role"] == role]

    def dispatched(self):
        return [(e["level"], e["warrior"], e["agent"]) for e in self.evs("dispatch")]

    def test_classification_routes(self):
        for n, want in [(1, (1, "gemini", "Hydrogen")), (5, (5, "chatgpt", "Sol")), (8, (8, "claude", "Sonnet"))]:
            with self.subTest(level=n):
                with neural.db() as c:
                    c.execute("DELETE FROM events")
                self.setup_fakes(gemini=(OK, lvl(n)))
                self.assertEqual(self.run_solve(f"tarefa {n}"), (0, "feito"))
                self.assertEqual(self.dispatched(), [want])

    def test_plan_pressure_moves_classifier_and_worker_but_not_manual_choice(self):
        self.setup_fakes(chatgpt=(OK, lvl(2)))
        def balance(name, *_):
            return dict(left=6, margin=-25, minutes=10080, reset=None) if name == "gemini" else dict(left=80, margin=40)
        with mock.patch.object(neural.plan_usage, "capacity", side_effect=balance):
            self.assertEqual(self.run_solve(), (0, "feito"))
            self.assertEqual(self.calls("classifier")[0]["tag"], "chatgpt")
            self.assertEqual(self.evs("dispatch")[0]["routing"]["origin"], 2)
            self.assertEqual(self.run_solve(level=2), (0, "feito"))
            self.assertEqual([x[0] for x in self.dispatched()], [5, 2])

    def test_all_plans_empty_make_no_calls(self):
        self.setup_fakes()
        with mock.patch.object(neural.plan_usage, "capacity", return_value=dict(left=0)):
            self.assertEqual(self.run_solve()[0], 1)
            self.assertEqual(self.evs("run_end")[-1]["status"], "quota")
            self.assertFalse(self.calls())

    def test_effort_args_reach_cli(self):
        self.setup_fakes()
        self.cfg["warriors"]["chatgpt"]["effort"] = {"extra": ["-c", "model_reasoning_effort=xhigh"]}
        self.cfg["tiers"][1]["agents"][1]["effort"] = "extra"  # Sol
        self.assertEqual(self.run_solve("tarefa", level=5), (0, "feito"))
        self.assertIn("model_reasoning_effort=xhigh", self.calls("worker")[0]["args"])

    def test_permission_mode_args_reach_cli(self):
        self.setup_fakes()
        self.cfg["warriors"]["chatgpt"]["permissions"] = {"edits": ["-s", "workspace-write"], "bypass": ["--yolo"]}
        self.cfg["permission"] = "bypass"
        self.assertEqual(self.run_solve("tarefa", level=5), (0, "feito"))
        self.assertIn("--yolo", self.calls("worker")[0]["args"])
        self.assertNotIn("workspace-write", self.calls("worker")[0]["args"])

    def test_classification_cache_skips_second_call(self):
        self.setup_fakes(gemini=(OK, lvl(2)))
        self.run_solve("Mesma  Tarefa")
        self.run_solve("mesma tarefa")  # normaliza caixa e espaços
        self.assertEqual(len(self.calls("classifier")), 1)
        self.assertEqual([e.get("cached", False) for e in self.evs("classified")], [False, True])
        self.assertEqual(neural.stats()["saved"]["classify_cache_hits"], 1)

    def test_quota_pauses_ai_for_next_runs(self):
        self.setup_fakes(gemini=("fail:429 quota", lvl(2)))
        self.run_solve("a")
        self.run_solve("b")  # Gemini em pausa: nem o orquestrador (Gemini) é chamado de novo
        self.assertEqual([c["tag"] for c in self.calls("worker")], ["gemini", "chatgpt", "chatgpt"])
        self.assertEqual(len(self.calls("classifier")), 1)

    def test_skills_are_injected_before_task(self):
        self.setup_fakes()
        self.cfg["skills"] = ["neural-core"]
        self.run_solve("x", level=4)
        self.assertTrue(self.calls("worker")[0]["stdin"].startswith("REGRAS DA EQUIPE:"))

    def test_many_tasks_run_in_parallel(self):
        self.setup_fakes(gemini=(OK, lvl(1)))
        ready = threading.Barrier(3, timeout=10)
        original = neural._solve
        def synchronized(*args):
            ready.wait()
            return original(*args)
        with contextlib.redirect_stderr(io.StringIO()), mock.patch.object(neural, "_solve", synchronized):
            results = neural.solve_many(["t1", "t2", "t3"], str(self.proj))
        self.assertEqual([c for c, _ in results], [0, 0, 0])
        self.assertEqual(len({e["run"] for e in self.evs("task")}), 3)

    def strategy(self, name, task="t"):
        with contextlib.redirect_stderr(io.StringIO()):
            return neural.solve_strategy(task, str(self.proj), None, name)

    def test_strategy_economia_skips_classification(self):
        self.setup_fakes()
        self.assertEqual(self.strategy("economia"), (0, "feito"))
        self.assertEqual(self.dispatched(), [(1, "gemini", "Hydrogen")])
        self.assertEqual(self.calls("classifier"), [])

    def test_strategy_dupla_passes_result_to_reviewer(self):
        self.setup_fakes(gemini=(OK, lvl(2)))
        self.assertEqual(self.strategy("dupla")[0], 0)
        self.assertEqual(self.dispatched(), [(2, "gemini", "Carbon"), (8, "claude", "Sonnet")])
        review = self.calls("worker")[1]["stdin"]
        self.assertIn("REVISOR.", review)
        self.assertIn("RESULTADO DA ETAPA ANTERIOR:\nfeito", review)
        self.assertEqual(self.evs("planned")[0]["subtasks"], ["Executor", "Revisor"])

    def test_strategy_stops_when_a_step_fails(self):
        self.setup_fakes(gemini=("fail", lvl(2)), chatgpt=("fail", OK), claude=("fail", OK))
        self.assertEqual(self.strategy("dupla")[0], 1)
        self.assertNotIn("REVISOR.", " ".join(c["stdin"] for c in self.calls("worker")))

    def test_strategy_conselho_runs_three_ais_then_judge(self):
        self.setup_fakes()
        self.assertEqual(self.strategy("conselho")[0], 0)
        got = self.dispatched()
        self.assertEqual(sorted(got[:3]), [(2, "gemini", "Carbon"), (5, "chatgpt", "Sol"), (8, "claude", "Sonnet")])
        self.assertEqual(got[3], (9, "claude", "Opus"))
        self.assertIn("[Proposta 3]", self.calls("worker")[3]["stdin"])

    def interrupted_strategy(self, name, marker):
        """Roda a estratégia e derruba o processo (simulado) quando a etapa com `marker` vai despachar."""
        class Crash(BaseException):
            pass
        original = neural.solve
        def solve(prompt, *a, **k):
            if marker in prompt:
                raise Crash
            return original(prompt, *a, **k)
        with mock.patch.object(neural, "solve", solve), self.assertRaises(Crash):
            self.strategy(name)
        neural.close_orphans()
        return self.evs("plan_start")[0]["run"]

    def test_strategy_resume_after_executor_calls_only_the_reviewer(self):
        self.setup_fakes(gemini=(OK, lvl(2)))
        old = self.interrupted_strategy("dupla", "REVISOR.")
        self.assertEqual(self.evs("plan_end")[-1]["status"], "interrupted")
        self.cfg["strategies"]["dupla"]["steps"][1]["level"] = 9  # o config mudou: vale o plano gravado
        before = len(self.calls("worker"))
        with neural.ThreadPoolExecutor(2) as pool:
            requests = [pool.submit(neural.reserve_resume, old) for _ in range(2)]
        self.assertEqual(sum(isinstance(f.exception(), ValueError) for f in requests), 1)
        args = next(f.result() for f in requests if not f.exception())
        self.assertEqual(list(args[-1]), [0])
        with contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(neural.run_resumed(*args)[0], 0)
        redo = self.calls("worker")[before:]
        self.assertEqual(len(redo), 1)  # só o revisor, sem nova classificação
        self.assertIn("REVISOR.", redo[0]["stdin"])
        self.assertIn("RESULTADO DA ETAPA ANTERIOR:\nfeito", redo[0]["stdin"])
        self.assertEqual(self.dispatched()[-1], (8, "claude", "Sonnet"))
        self.assertEqual(self.evs("plan_start")[-1]["strategy"], "dupla")
        self.assertEqual(self.evs("plan_end")[-1]["status"], "ok")
        self.assertIsNone(neural.resumable(old))

    def test_strategy_resume_keeps_parallel_and_skipped_steps(self):
        self.setup_fakes()
        self.cfg["verify_cmd"] = "tests"
        self.cfg["strategies"]["x"] = {"steps": [
            {"name": "Exec", "level": 2}, {"name": "Rev", "level": 8, "skip_if_verified": True, "role": "REV."},
            {"name": "Par", "levels": [2, 5], "role": "PAR."}, {"name": "Fim", "level": 9, "role": "FIM."}]}
        with mock.patch.object(neural, "verify_ok", return_value=(True, "ok")):
            old = self.interrupted_strategy("x", "FIM.")
            done = neural.resumable(old)[-1]
            self.assertEqual(sorted(done), [0, 1, 2])
            self.assertTrue(done[1]["skipped"])
            before = len(self.calls("worker"))
            with contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(neural.resume_plan(old)[0], 0)
        redo = self.calls("worker")[before:]
        self.assertEqual(len(redo), 1)
        self.assertIn("FIM.", redo[0]["stdin"])
        self.assertIn("[Proposta 2]", redo[0]["stdin"])
        self.assertNotIn("REV.", " ".join(c["stdin"] for c in self.calls("worker")))

    def test_check_strategies_rejects_bad_custom_model(self):
        for bad in ({"x": {"steps": []}}, {"x": {"steps": [{"level": 10}]}}, {"x": {"steps": [{"levels": "2"}]}}):
            with self.assertRaises(ValueError):
                neural.check_strategies(bad, "x")
        neural.check_strategies({"x": {"steps": [{"level": "auto"}, {"levels": [1, 9], "role": "r"}]}}, "x")
        with self.assertRaises(ValueError):
            neural.check_strategies({"x": {"steps": [{}]}}, "y")

    def test_plan_splits_and_links_subtasks(self):
        plan = 'reply:{"subtasks": ["parte A", "parte B"]}'
        self.setup_fakes(gemini=(OK, plan))
        self.cfg["warriors"]["gemini"]["cmd"][4] = plan
        with contextlib.redirect_stderr(io.StringIO()):
            code, answer = neural.solve_plan("tarefa grande", str(self.proj))
        self.assertEqual(code, 0)
        parent = self.evs("planned")[0]["run"]
        self.assertEqual(self.evs("planned")[0]["subtasks"], ["parte A", "parte B"])
        self.assertEqual({e["parent"] for e in self.evs("task")}, {parent})
        self.assertIn("[2] parte B", answer)

    def plan_with(self, plan, **fakes):
        self.setup_fakes(**fakes)
        self.cfg["warriors"]["gemini"]["cmd"][4] = plan
        with contextlib.redirect_stderr(io.StringIO()):
            return neural.solve_plan("tarefa grande", str(self.proj))

    def test_plan_dependent_part_waits_and_gets_the_result(self):
        plan = ('reply:{"subtasks": [{"task": "backend", "level": 1}, {"task": "frontend", "level": 4, "after": [1]},'
                ' {"task": "docs", "level": 7}]}')
        code, _ = self.plan_with(plan, gemini=("sleep1", "x"))
        self.assertEqual(code, 0)
        self.assertEqual(self.evs("planned")[0]["deps"], [[], [0], []])
        order = [(e["type"], e.get("level")) for e in self.evs() if e["type"] in ("result", "dispatch")]
        self.assertLess(order.index(("result", 1)), order.index(("dispatch", 4)))  # frontend só depois do backend
        # Partes independentes podem começar em qualquer ordem. G-03 testa a sobreposição separadamente.
        self.assertIn(("dispatch", 7), order)
        self.assertNotIn("folder", [e["reason"] for e in self.evs("waiting")])
        front = next(c["stdin"] for c in self.calls("worker") if "frontend" in c["stdin"])
        self.assertIn("JÁ FEITO ANTES", front)
        self.assertIn("[1] backend\nfeito", front)

    def test_plan_parts_work_in_their_own_copies_and_merge(self):
        (self.proj / "base.txt").write_text("antes\n", encoding="utf-8")
        plan = 'reply:{"subtasks": [{"task": "@write a.txt A", "level": 1}, {"task": "@write b.txt B", "level": 1}]}'
        code, _ = self.plan_with(plan, gemini=("sleep1", "x"))
        self.assertEqual(code, 0)
        self.assertEqual((self.proj / "a.txt").read_text(encoding="utf-8"), "A\n")
        self.assertEqual((self.proj / "b.txt").read_text(encoding="utf-8"), "B\n")
        self.assertEqual((self.proj / "base.txt").read_text(encoding="utf-8"), "antes\n")
        dirs = {Path(c["cwd"]) for c in self.calls("worker")}
        self.assertEqual(len(dirs), 2)
        self.assertNotIn(self.proj, dirs)  # cada parte na sua cópia, nunca na pasta real
        kinds = [e["type"] for e in self.evs() if e["type"] in ("dispatch", "result")]
        self.assertEqual(kinds[:2], ["dispatch", "dispatch"])  # as duas trabalhando ao mesmo tempo
        self.assertEqual(sorted(f for e in self.evs("merge") for f in e["files"]), ["a.txt", "b.txt"])
        self.assertFalse(any(d.exists() for d in dirs))  # cópias apagadas
        self.assertEqual(neural.diff_of(self.evs("changes")[0]["run"]).count("+++"), 1)  # diff da parte segue legível

    def test_plan_conflict_is_resolved_by_an_ai(self):
        (self.proj / "f.txt").write_text("x\n", encoding="utf-8")
        plan = 'reply:{"subtasks": [{"task": "@write f.txt A", "level": 1}, {"task": "@write f.txt B", "level": 1}]}'
        code, _ = self.plan_with(plan)
        self.assertEqual(code, 0)
        self.assertEqual(sorted((self.proj / "f.txt").read_text(encoding="utf-8").split()), ["A", "B"])
        self.assertEqual(self.evs("merge")[1]["conflicts"], ["f.txt"])
        self.assertTrue(self.evs("merged")[0]["ok"])
        self.assertIn("CONFLITO DE MERGE", self.calls("worker")[-1]["stdin"])

    def test_failed_part_is_not_merged(self):
        plan = 'reply:{"subtasks": [{"task": "@write a.txt A", "level": 9}, {"task": "@write b.txt B", "level": 1}]}'
        code, _ = self.plan_with(plan, claude=("fail", "fail"))
        self.assertEqual(code, 1)
        self.assertFalse((self.proj / "a.txt").exists())  # a parte do Claude falhou: a cópia dela é descartada
        self.assertTrue((self.proj / "b.txt").exists())

    def test_each_run_records_its_file_changes(self):
        self.setup_fakes(gemini=("spawnwrite", lvl(1)))
        (self.proj / "x.txt").write_text("1", encoding="utf-8")
        self.run_solve("t", level=1)
        ch = self.evs("changes")[0]
        self.assertEqual([f["path"] for f in ch["files"]], ["feito.txt"])
        self.assertEqual(ch["run"], self.evs("task")[0]["run"])

    def test_continue_resumes_the_same_cli_session(self):
        self.setup_fakes(chatgpt=('reply:{"session_id": "sess-1234-abcd"} pronto', OK))
        self.cfg["warriors"]["chatgpt"]["resume"] = ["resume", "{session}", "-"]
        self.assertEqual(self.run_solve("primeira", level=4)[0], 0)
        old = self.evs("task")[0]["run"]
        self.assertEqual(self.evs("result")[0]["session"], "sess-1234-abcd")
        self.assertNotIn("resume", self.calls("worker")[0]["args"])  # a 1ª chamada não retoma nada
        with contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(neural.continue_run(old, "e agora?")[0], 0)
        self.assertEqual(self.calls("worker")[1]["args"][-3:], ["resume", "sess-1234-abcd", "-"])
        self.assertEqual(self.evs("task")[1]["follows"], old)
        self.assertEqual([d[0] for d in self.dispatched()], [4, 4])  # mesma IA, sem classificar
        self.assertIsNone(neural.continuable("nada"))
        self.assertIsNone(getattr(neural._ctx, "resume"))  # não vaza para a próxima tarefa da thread

    def test_resume_uses_confirmed_part_instead_of_task_prefix(self):
        neural._ctx.run = "p"
        neural.emit("plan_start", task="x", cwd=str(self.proj))
        neural.emit("planned", subtasks=["API", "API web", "API"], receipts=True)
        neural.emit("part_ready", part=1, answer="web")
        neural.emit("plan_end", status="interrupted")
        self.assertEqual(neural.resumable("p")[-1], {1: "web"})

    def test_restart_after_exit_between_checkout_and_receipt(self):
        program = """
import os, neural
from pathlib import Path
cwd = str(neural.DATA / "proj")
neural._ctx.run = "crash"
neural.emit("plan_start", task="x", cwd=cwd)
neural.emit("planned", subtasks=["a", "b"], receipts=True)
copy, base = neural.make_copy(cwd, "part")
(copy / "output.txt").write_text("done")
neural.merge_part(cwd, base, neural.snapshot(copy), 0, "done")
os._exit(37)
"""
        env = dict(os.environ, NEURAL_HOME=str(self.tmp))
        env.pop("NEURAL_PROJECTS", None)
        child = subprocess.run([sys.executable, "-c", program], cwd=neural.ROOT, env=env, timeout=30)
        self.assertEqual(child.returncode, 37)
        neural.close_orphans()
        self.assertEqual(neural.reserve_resume("crash")[-1], {0: "done"})
        self.assertEqual((self.proj / "output.txt").read_text(), "done")

    def test_exit_between_two_files_keeps_manual_edit_and_blocks_dependents(self):
        for name in ("a.txt", "b.txt"):
            (self.proj / name).write_text("old")
        program = """
import os, neural
cwd = str(neural.DATA / "proj")
neural._ctx.run = "half"
neural.emit("plan_start", task="x", cwd=cwd)
neural.emit("planned", subtasks=["a", "b"], deps=[[], [0]], receipts=True)
copy, base = neural.make_copy(cwd, "part")
for name in ("a.txt", "b.txt"):
    (copy / name).write_text("new")
real = neural.git
def git(path, *args, **kw):
    if args[0] == "checkout-index" and "--stdin" in args:  # escreve só o 1º arquivo e cai
        real(path, "checkout-index", "-f", "--", kw["stdin"].split("\\0")[0])
        os._exit(37)
    return real(path, *args, **kw)
neural.git = git
neural.merge_part(cwd, base, neural.snapshot(copy), 0, "done")
"""
        env = dict(os.environ, NEURAL_HOME=str(self.tmp))
        env.pop("NEURAL_PROJECTS", None)
        child = subprocess.run([sys.executable, "-c", program], cwd=neural.ROOT, env=env, timeout=30)
        self.assertEqual(child.returncode, 37)
        neural.close_orphans()
        written = next(n for n in ("a.txt", "b.txt") if (self.proj / n).read_text() == "new")
        other = ({"a.txt", "b.txt"} - {written}).pop()
        with self.assertRaisesRegex(ValueError, f"aplicados: {written}; não aplicados: {other}"):
            neural.reserve_resume("half")  # meio aplicado: não reaplica nem libera a parte 2
        (self.proj / written).write_text("manual")
        with self.assertRaisesRegex(ValueError, f"editados depois: {written}"):
            neural.reserve_resume("half")
        self.assertEqual((self.proj / written).read_text(), "manual")
        self.assertEqual(len(self.evs("plan_start")), 1)  # nenhuma continuação reservada
        (self.proj / written).write_text("old")  # o usuário desfaz: a parte roda de novo do zero
        self.assertEqual(neural.reserve_resume("half")[-1], {})

    def test_resume_reconciles_interrupted_checkout_without_overwriting_edits(self):
        cwd = str(self.proj)
        neural._ctx.run = "merge"
        neural.emit("plan_start", task="x", cwd=cwd)
        neural.emit("planned", subtasks=["a", "b"], receipts=True)
        before = neural.snapshot(cwd)
        file = self.proj / "a.txt"
        file.write_text("applied")
        after = neural.snapshot(cwd)
        neural.emit("merge_pending", part=0, before=before, after=after,
                    files=["a.txt"], conflicts=[], answer="done")
        neural.close_orphans()
        file.write_text("manual")
        with self.assertRaisesRegex(ValueError, "a.txt"):
            neural.reserve_resume("merge")
        self.assertEqual(file.read_text(), "manual")
        file.write_text("applied")
        (self.proj / "other").write_text("unrelated")
        self.assertEqual(neural.reserve_resume("merge")[-1], {0: "done"})

    def test_concurrent_resumes_reserve_one_continuation(self):
        neural._ctx.run = "p"
        neural.emit("plan_start", task="x", cwd=str(self.proj))
        neural.emit("planned", subtasks=["a"], receipts=True)
        neural.emit("plan_end", status="interrupted")
        with neural.ThreadPoolExecutor(2) as pool:
            requests = [pool.submit(neural.reserve_resume, "p") for _ in range(2)]
        self.assertEqual(sum(isinstance(f.exception(), ValueError) for f in requests), 1)
        self.assertEqual(sum(e.get("resumed") == "p" for e in self.evs("plan_start")), 1)

    def test_integrated_verification_can_reject_successful_parts(self):
        self.cfg["verify_cmd"] = "tests"
        with mock.patch.object(neural, "verify_ok", return_value=(False, "failed after merge")):
            code, _ = neural.run_plan(str(self.proj), "p", [("a", None, []), ("b", None, [])], {0: "a", 1: "b"})
        self.assertEqual(code, 1)
        self.assertTrue(self.evs("verify")[-1]["integrated"])
        self.assertEqual(self.evs("plan_end")[-1]["status"], "partial")

    def test_resume_plan_reruns_only_unfinished_parts(self):
        plan = ('reply:{"subtasks": [{"task": "backend", "level": 1}, {"task": "frontend", "level": 9, "after": [1]},'
                ' {"task": "docs", "level": 4}]}')
        code, _ = self.plan_with(plan, claude=("fail", "fail"))  # o frontend (Claude) falha
        self.assertEqual(code, 1)
        old = self.evs("plan_start")[0]["run"]
        self.assertIsNone(neural.resumable("nada"))
        self.setup_fakes()  # agora o Claude funciona
        before = len(self.calls("worker"))
        with contextlib.redirect_stderr(io.StringIO()):
            code, answer = neural.resume_plan(old)
        self.assertEqual(code, 0)
        redo = self.calls("worker")[before:]
        self.assertEqual(len(redo), 1)  # só o frontend; backend e docs não gastam de novo
        self.assertIn("frontend", redo[0]["stdin"])
        self.assertIn("[1] backend\nfeito", redo[0]["stdin"])  # recebe o resultado guardado do backend
        self.assertEqual(self.evs("plan_end")[-1]["status"], "ok")
        self.assertIsNone(neural.resumable(old))  # já retomado
        with self.assertRaises(ValueError):
            neural.resume_plan(old)

    def test_plan_part_does_not_run_when_its_dependency_failed(self):
        plan = 'reply:{"subtasks": [{"task": "backend", "level": 9}, {"task": "frontend", "level": 1, "after": [1]}]}'
        code, answer = self.plan_with(plan, claude=("fail", "fail"))
        self.assertEqual(code, 1)
        self.assertEqual(len(self.evs("task")), 1)  # o frontend nem começou
        self.assertIn("não rodou", answer)

    def test_stream_input_sends_the_task_as_one_json_line(self):
        self.setup_fakes(gemini=(OK, lvl(1)))
        self.cfg["warriors"]["gemini"]["stream_input"] = True
        self.run_solve("tarefa com acento: ação")
        sent = json.loads(self.calls("worker")[0]["stdin"])
        self.assertEqual(sent["event"], "user")
        self.assertTrue(sent["message"]["content"].endswith("tarefa com acento: ação"))
        self.assertNotIn("tarefa com acento", " ".join(self.calls("worker")[0]["args"]))

    def test_unparseable_classification_falls_back_to_5(self):
        self.setup_fakes(gemini=(OK, "reply:lixo sem json"))
        self.assertEqual(self.run_solve()[0], 0)
        self.assertEqual(self.dispatched(), [(5, "chatgpt", "Sol")])
        self.assertEqual(len(self.evs("classify_failed")), 1)
        self.assertEqual(self.evs("classified")[0]["level"], 5)

    def test_success_first_try_is_one_dispatch(self):
        self.setup_fakes(gemini=(OK, lvl(2)))
        self.assertEqual(self.run_solve(), (0, "feito"))
        self.assertEqual(len(self.evs("dispatch")), 1)
        self.assertEqual(len(self.calls("worker")), 1)

    def test_escalar_jumps_same_strength_2_to_5_to_8(self):
        self.setup_fakes(gemini=(ESC, lvl(2)), chatgpt=(ESC, ESC))
        self.assertEqual(self.run_solve(), (0, "feito"))
        self.assertEqual([d[0] for d in self.dispatched()], [2, 5, 8])
        self.assertEqual([e["ok"] for e in self.evs("result")], [False, False, True])

    def test_all_fail_exit_1_last_chance_is_opus(self):
        self.setup_fakes(gemini=(ESC, lvl(1)), chatgpt=(ESC, ESC), claude=(ESC, ESC))
        code, reason = self.run_solve()
        self.assertEqual(code, 1)
        self.assertEqual([d[0] for d in self.dispatched()], [1, 4, 7, 9])
        self.assertEqual(self.evs("run_end")[0]["attempts"], 4)
        self.assertIn("motivo-xyz", reason)

    def test_silent_cli_crash_skips_ai_without_spending_opus(self):
        self.setup_fakes(gemini=("fail", lvl(1)), chatgpt=("fail", "fail"), claude=("fail", "fail"))
        code, reason = self.run_solve()
        self.assertEqual(code, 1)
        self.assertEqual([d[0] for d in self.dispatched()], [1, 4, 7])  # caiu sem resposta: não é culpa da tarefa
        self.assertNotIn("Motivo", " ".join(c["stdin"] for c in self.calls("worker")))
        self.assertIn("boom", reason)

    def test_escalar_can_jump_to_the_level_it_asks(self):
        self.setup_fakes(gemini=("reply:ESCALAR: 8 precisa de muito contexto", lvl(1)))
        self.assertEqual(self.run_solve()[0], 0)
        self.assertEqual([d[0] for d in self.dispatched()], [1, 8])

    def test_blocked_stops_and_asks_without_escalating(self):
        self.setup_fakes(gemini=("reply:BLOQUEADO: qual banco de dados usar?", lvl(1)))
        code, answer = self.run_solve()
        self.assertEqual(code, 1)
        self.assertEqual([d[0] for d in self.dispatched()], [1])  # nem o Opus nem ninguém mais
        end = self.evs("run_end")[0]
        self.assertEqual((end["status"], end["answer"]), ("blocked", "qual banco de dados usar?"))
        self.assertIn("BLOQUEADO", self.calls("worker")[0]["stdin"])  # a regra ensina a saída

    def test_success_after_escalation_is_remembered(self):
        self.setup_fakes(gemini=(ESC, lvl(2)))
        self.run_solve("mesma")
        self.run_solve("mesma")
        self.assertEqual([d[0] for d in self.dispatched()], [2, 5, 5])  # 2ª vez vai direto ao nível que resolveu
        self.assertEqual(len(self.calls("classifier")), 1)

    def test_simple_task_is_triaged_locally(self):
        self.setup_fakes()
        self.run_solve("liste os arquivos .py")
        self.assertEqual(self.calls("classifier"), [])
        self.assertEqual(self.dispatched(), [(1, "gemini", "Hydrogen")])

    def test_required_context_is_never_silently_truncated(self):
        self.setup_fakes()
        self.cfg["prompt_max_chars"] = 100
        self.assertEqual(self.run_solve("x" * 101, 1)[0], 1)
        self.assertEqual(self.evs("run_end")[-1]["status"], "blocked")
        self.assertFalse(self.calls())

    def test_plan_mode_rejects_an_incompatible_cli_before_dispatch(self):
        self.setup_fakes()
        self.cfg["permission"] = "plan"
        self.cfg["warriors"]["gemini"].update(version=["version"], permissions={"plan": ["--mode", "plan"]})
        with mock.patch.object(neural, "cli_version", return_value="1.0"), \
                mock.patch.object(neural, "permission_supported", return_value=False):
            self.assertEqual(self.run_solve("task", 1)[0], 1)
        self.assertFalse(self.calls())

    def test_unsupported_plan_mode_never_starts_worker(self):
        self.setup_fakes()
        self.cfg["permission"] = "plan"
        self.assertEqual(self.run_solve("task", 1)[0], 1)
        self.assertFalse(self.calls())

    def test_junit_checks_missing_cases_even_with_zero_exit_code(self):
        reports = iter(['<testcase name="a"/><testcase name="b"/><testcase name="c"/>',
                        '<testcase name="a"/><testcase name="b"><skipped/></testcase>'])
        def run(path, cwd):
            Path(path).write_text("<testsuite>" + next(reports) + "</testsuite>")
            return True, ""
        with mock.patch.object(neural, "verify_ok", side_effect=run):
            base = neural.verify_report("{junit}", self.proj)
            result = neural.verify_report("{junit}", self.proj, base)
        self.assertTrue(base["ok"])
        self.assertFalse(result["ok"])
        self.assertEqual(result["missing"], ["::b", "::c"])
        self.assertEqual(result["counts"], {"passed": 1, "skipped": 1})

    def test_verify_cmd_failure_escalates(self):
        self.setup_fakes(gemini=(OK, lvl(1)))
        flag = self.tmp / "linha-de-base"  # passa na linha de base (cria o arquivo) e falha depois de cada tentativa
        cmd = (f'"{sys.executable}" -c "import pathlib,sys; f=pathlib.Path(r\'{flag}\'); '
               f'sys.exit(1) if f.exists() else f.touch()"')
        code, _ = self.run_verify(cmd)  # a tarefa quebrou os testes do projeto
        self.assertEqual([d[0] for d in self.dispatched()], [1, 4, 7, 9])
        self.assertEqual(self.evs("result")[0]["status"], "unverified")
        self.assertEqual(code, 1)
        self.assertEqual([v["ok"] for v in self.evs("verify")], [False] * 4)  # aba Testes: um resultado por tentativa

    def test_new_failure_is_detected_even_when_baseline_is_red(self):
        self.setup_fakes(gemini=(OK, lvl(1)))
        with mock.patch.object(neural, "verify_ok", side_effect=[
                (False, "FAILED old.py::test_a"), (False, "FAILED old.py::test_a\nFAILED new.py::test_b"),
                (True, "")]):
            code, _ = self.run_verify("pytest")
        self.assertEqual(code, 0)
        self.assertEqual(self.evs("verify")[0]["regressions"], ["new.py::test_b"])
        self.assertEqual(self.evs("result")[0]["status"], "unverified")

    def test_verify_already_failing_before_does_not_escalate(self):
        self.setup_fakes(gemini=(OK, lvl(1)))
        code, _ = self.run_verify(f'"{sys.executable}" -c "raise SystemExit(1)"')
        self.assertEqual(code, 0)
        self.assertEqual([d[0] for d in self.dispatched()], [1])  # antes subia até o Opus
        self.assertEqual(self.evs("verify_baseline")[0]["ok"], False)

    def test_verify_fixed_by_the_task_counts_as_verified(self):
        flag = self.tmp / "consertado"  # 1ª execução (linha de base) falha e cria o arquivo; a 2ª passa
        cmd = (f'"{sys.executable}" -c "import pathlib,sys; f=pathlib.Path(r\'{flag}\'); '
               f'sys.exit(0) if f.exists() else (f.touch(), sys.exit(1))"')
        self.setup_fakes(gemini=(OK, lvl(1)))
        self.assertEqual(self.run_verify(cmd)[0], 0)
        self.assertEqual(self.evs("verify_baseline")[0]["ok"], False)
        self.assertTrue(neural._ctx.verified)

    def run_verify(self, cmd):
        with contextlib.redirect_stderr(io.StringIO()):
            return neural.solve("tarefa", str(self.proj), None, None, cmd)

    def test_handoff_reaches_next_ai(self):
        self.setup_fakes(gemini=(ESC, lvl(2)), chatgpt=(ESC, ESC))
        self.run_solve("minha-tarefa")
        w = self.calls("worker")
        self.assertNotIn("Motivo:", w[0]["stdin"])
        self.assertIn("minha-tarefa", w[1]["stdin"])
        self.assertIn("Motivo: ESCALAR: motivo-xyz", w[1]["stdin"])
        self.assertIn("Motivo: ESCALAR: motivo-xyz", w[2]["stdin"])
        self.assertIn("(Carbon)", w[1]["stdin"])
        self.assertIn("(Sol)", w[2]["stdin"])

    def test_classifier_cwd_is_root_worker_cwd_is_task_cwd(self):
        self.setup_fakes(gemini=(OK, lvl(1)))
        self.run_solve()
        c, w = self.calls("classifier")[0], self.calls("worker")[0]
        self.assertTrue(os.path.samefile(c["cwd"], neural.ROOT))
        self.assertTrue(os.path.samefile(w["cwd"], self.proj))

    def test_secret_env_stripped(self):
        bad = {"ANTHROPIC_API_KEY": "x", "CLAUDE_CODE_SESSION": "x", "claudecode": "x", "OPENAI_API_KEY": "x",
               "CODEX_API_KEY": "x", "GEMINI_API_KEY": "x", "GOOGLE_API_KEY": "x", "OPENAI_BASE_URL": "x",
               "GOOGLE_GENAI_USE_VERTEXAI": "x", "KEEP_ME": "1", "CLAUDE_CODE_GIT_BASH_PATH": "x"}
        keep = {"KEEP_ME", "CLAUDE_CODE_GIT_BASH_PATH"}
        with mock.patch.dict(os.environ, bad):
            self.setup_fakes(gemini=(ESC, lvl(1)), chatgpt=(ESC, ESC))
            self.run_solve()
        self.assertEqual(len(self.calls()), 4)
        for call in self.calls():
            env = {k.upper() for k in call["env"]}
            self.assertFalse(env & {k.upper() for k in bad if k not in keep}, call["tag"])
            self.assertTrue(keep <= env, call["tag"])

    def test_timeout_is_failure_and_escalates(self):
        self.cfg["timeout_seconds"] = 2
        self.setup_fakes(gemini=("sleep", lvl(1)))
        self.assertEqual(self.run_solve(), (0, "feito"))
        self.assertEqual([d[0] for d in self.dispatched()], [1, 4])
        first = self.evs("result")[0]
        self.assertEqual((first["ok"], first["rc"], first["status"]), (False, -1, "timeout"))
        self.assertIn("Estourou o tempo", first["output"])
        self.assertNotIn("argv", first["output"])

    def test_classifier_timeout_falls_back_to_5(self):
        self.cfg["classify_timeout_seconds"] = 2
        self.setup_fakes(gemini=(OK, "sleep"))
        self.assertEqual(self.run_solve()[0], 0)
        self.assertEqual(self.dispatched()[0][0], 5)

    def test_event_order(self):
        self.setup_fakes(gemini=(ESC, lvl(2)))
        self.run_solve()
        self.assertEqual([e["type"] for e in self.evs()],
                         ["task", "classify_start", "classified", "dispatch", "result", "dispatch", "result", "run_end"])
        self.assertEqual(len({e["run"] for e in self.evs()}), 1)
        self.assertEqual(self.evs("task")[0]["task"], "tarefa")

    def test_explicit_level_skips_classifier(self):
        self.setup_fakes()
        self.run_solve(level=9)
        self.assertEqual(self.calls("classifier"), [])
        self.assertEqual([e["type"] for e in self.evs()], ["task", "dispatch", "result", "run_end"])

    def test_prompt_as_argument_and_json_tokens(self):
        # como o agy: prompt no argumento, resposta e tokens num envelope JSON
        env = 'reply:{"response": "feito", "usage": {"total_tokens": 42}}'
        self.setup_fakes()
        self.cfg["warriors"]["gemini"] = {"cmd": [sys.executable, FAKE, "gemini", env, env, "{prompt}"], "json": "response"}
        self.assertEqual(self.run_solve("minha-tarefa", level=1), (0, "feito"))
        self.assertIn("minha-tarefa", self.calls("worker")[0]["stdin"])
        self.assertEqual(self.evs("result")[0]["tokens"], 42)
        self.assertEqual(self.evs("run_end")[0]["tokens"], 42)

    def test_classifier_missing_falls_back_to_5(self):
        self.setup_fakes()
        self.cfg["warriors"]["gemini"]["cmd"] = ["cli-que-nao-existe-xyz"]
        self.assertEqual(self.run_solve(), (0, "feito"))
        self.assertEqual(self.dispatched(), [(5, "chatgpt", "Sol")])

    def test_quota_skips_ai_without_handoff(self):
        self.setup_fakes(gemini=("fail:429 RESOURCE_EXHAUSTED", lvl(2)))
        self.assertEqual(self.run_solve(), (0, "feito"))
        self.assertEqual(self.evs("result")[0]["status"], "quota")
        self.assertNotIn("Motivo:", self.calls("worker")[1]["stdin"])

    def test_claude_quota_does_not_retry_opus(self):
        self.setup_fakes(claude=("fail:usage limit reached", OK))
        self.assertEqual(self.run_solve(level=7)[0], 1)
        self.assertEqual([d[0] for d in self.dispatched()], [7])

    def test_empty_output_escalates(self):
        self.setup_fakes(gemini=("reply:", lvl(1)))
        self.run_solve()
        self.assertEqual([d[0] for d in self.dispatched()], [1, 4])

    def test_timeout_kills_process_tree(self):
        # Sem matar a árvore, o neto segura o pipe e o Windows trava 30s no communicate().
        self.cfg["timeout_seconds"] = 2
        self.setup_fakes(gemini=("spawn", lvl(1)))
        t = __import__("time").time()
        self.run_solve()
        self.assertLess(__import__("time").time() - t, 15)

    def wait_for(self, kind, n=1):
        import time
        for _ in range(200):
            if len(self.evs(kind)) >= n:
                return self.evs(kind)
            time.sleep(0.05)
        self.fail(f"evento {kind} não chegou")

    def test_cancel_kills_the_cli_and_does_not_escalate(self):
        import threading, time
        self.setup_fakes(gemini=("spawn", lvl(1)))
        th = threading.Thread(target=self.run_solve, kwargs={"level": 1})
        th.start()
        run = self.wait_for("dispatch")[0]["run"]
        time.sleep(0.5)  # o processo já subiu
        t = time.time()
        self.assertEqual(neural.cancel(run), 1)
        th.join(15)
        self.assertFalse(th.is_alive())
        self.assertLess(time.time() - t, 10)  # a árvore morreu: sem esperar os 30 s do neto
        self.assertEqual(self.evs("run_end")[0]["status"], "cancelled")
        self.assertEqual(len(self.evs("dispatch")), 1)  # parar não é falha: não sobe para a próxima IA

    def test_cancel_parent_stops_running_and_queued_children(self):
        import threading
        self.cfg["max_parallel"] = 1
        plan = 'reply:{"subtasks": ["parte A", "parte B"]}'
        self.setup_fakes(gemini=("sleep", plan), chatgpt=("sleep", OK), claude=("sleep", OK))
        with mock.patch.object(neural, "SLOTS", threading.BoundedSemaphore(1)):
            out = []
            th = threading.Thread(target=lambda: out.append(neural.solve_plan("tarefa grande", str(self.proj))))
            with contextlib.redirect_stderr(io.StringIO()):
                th.start()
                self.wait_for("dispatch")
                neural.cancel(self.evs("plan_start")[0]["run"])
                th.join(15)
        self.assertFalse(th.is_alive())
        self.assertEqual(out[0][0], 1)
        self.assertEqual(self.evs("plan_end")[0]["status"], "cancelled")
        self.assertEqual(len(self.evs("task")), 1)  # a parte que estava na fila nem começou
        self.assertEqual([e["status"] for e in self.evs("run_end")], ["cancelled"])


if __name__ == "__main__":
    unittest.main()
