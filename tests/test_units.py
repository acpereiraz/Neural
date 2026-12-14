import sys
import unittest
from unittest import mock
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import neural
from neural import agent_for, asked_level, next_level, parse_level, parse_subtasks, status_of, tokens_of, triage


class Units(unittest.TestCase):
    def test_parallel_reservations_and_cleanup(self):
        with mock.patch.object(neural.plan_usage, "capacity", return_value=dict(left=90, margin=50, minutes=300, reset=None)):
            with self.assertRaises(RuntimeError):
                with neural.reserve_level(3, True, {}) as a, neural.reserve_level(3, True, {}) as b:
                    with neural.reserve_level(3, True, {}) as c:
                        self.assertEqual([a[0], b[0], c[0]], [3, 6, 9])
                        raise RuntimeError
            self.assertEqual(neural.route_level(3, {}, 100)[0], 3)
            self.assertIsNone(neural.route_level(8, {"claude": 500}, 100)[0])

    def test_next_level(self):
        # mesma força na próxima IA; no Claude a última chance é o Opus
        self.assertEqual([next_level(n) for n in (1, 3, 4, 6, 7, 8, 9)], [4, 6, 7, 9, 9, 9, 10])
        self.assertEqual(next_level(2, infra=True), 5)
        self.assertEqual(next_level(7, infra=True), 10)  # cota do Claude acabou: não tenta o Opus

    def test_parse_level(self):
        self.assertEqual(parse_level('{"level": 7, "reason": "x"}'), 7)
        self.assertEqual(parse_level('```json\n{"level":"3"}\n```'), 3)
        self.assertIsNone(parse_level("sem json"))
        self.assertIsNone(parse_level('{"level": 0}'))
        self.assertIsNone(parse_level('{"level": 10}'))
        self.assertIsNone(parse_level('{"level": <1-9>}'))

    def test_agent_for(self):
        self.assertEqual([agent_for(n)[0]["warrior"] for n in (1, 3, 4, 6, 7, 9)],
                         ["gemini"] * 2 + ["chatgpt"] * 2 + ["claude"] * 2)
        self.assertEqual(agent_for(1)[1]["name"], "Hydrogen")
        self.assertEqual(agent_for(3)[1]["name"], "Neon")
        self.assertEqual(agent_for(9)[1]["name"], "Opus")

    def test_status_of(self):
        self.assertEqual(status_of(0, "feito", ""), "ok")
        self.assertEqual(status_of(0, "Escalar o serviço exige um load balancer.", ""), "ok")
        self.assertEqual(status_of(0, "ESCALAR: grande demais", ""), "escalate")
        self.assertEqual(status_of(0, "**ESCALAR:** grande demais", ""), "escalate")
        self.assertEqual(status_of(0, "", ""), "escalate")
        self.assertEqual(status_of(1, "", "Error 429 RESOURCE_EXHAUSTED"), "quota")
        self.assertEqual(status_of(1, "Credit balance is too low", ""), "quota")
        self.assertEqual(status_of(41, "Please set an Auth method", ""), "auth")
        self.assertEqual(status_of(1, "", "SyntaxError"), "error")

    def test_tokens_of(self):
        claude = ('{"result": "pong", "usage": {"input_tokens": 9, "cache_creation_input_tokens": 23040, '
                  '"cache_read_input_tokens": 0, "output_tokens": 40, "server_tool_use": {"x": 1}}}')
        self.assertEqual(tokens_of({"json": "result"}, claude, ""), ("pong", "", 23089, 0))
        agy = '{"status": "ERROR", "response": "", "error": "quota exceeded", "usage": {"total_tokens": 7}}'
        self.assertEqual(tokens_of({"json": "response"}, agy, ""), ("", "quota exceeded", 7, 0))
        codex_err = "codex\npong\ntokens used\n6,587"
        self.assertEqual(tokens_of({}, "ok", "x\n\x1b[2mtokens used\x1b[0m\n9,990")[2], 9990)  # codex com cor
        self.assertEqual(tokens_of({}, "pong", codex_err), ("pong", codex_err, 6587, 0))
        self.assertEqual(tokens_of({"json": "result"}, "crash antes do json", ""), ("crash antes do json", "", None, 0))
        warm = '{"result": "ok", "usage": {"input_tokens": 9, "cache_creation_input_tokens": 7790, "cache_read_input_tokens": 15414, "output_tokens": 42}}'
        self.assertEqual(tokens_of({"json": "result"}, warm, ""), ("ok", "", 7841, 15414))  # cache separado

    def test_tokens_of_denied_permission_escalates_with_reason(self):
        out = ('{"event":"result","result":{"status":"SUCCESS","response":"","usage":{"total_tokens":10398},'
               '"denied_actions":[{"action":"command","display_name":"Bash"}]}}')  # saída real do agy, 2026-12-11
        text = tokens_of({"json": "response"}, out, "")[0]
        self.assertEqual(status_of(0, text, ""), "escalate")
        self.assertIn("Bash", text)

    def test_tokens_of_agy_stream_json(self):
        out = '{"event":"init","conversation_id":"e2","init":{"model":"gemini-4-hydrogen"}}\n{"event":"step_update","step_update":{"step_index":1,"state":"ACTIVE","text_delta":"pong"}}\n{"event":"result","result":{"conversation_id":"e2","status":"SUCCESS","response":"pong\\n","usage":{"input_tokens":10014,"output_tokens":14,"thinking_tokens":12,"cache_read_tokens":0,"total_tokens":10028}}}'  # saída real do agy 2026-12 com --output-format stream-json
        self.assertEqual(tokens_of({"json": "response"}, out, ""), ("pong\n", "", 10028, 0))

    def test_tokens_of_agy_total_already_excludes_cache(self):  # bug real: ficava negativo com cache
        out = '{"event":"result","result":{"response":"ok","usage":{"input_tokens":14419,"output_tokens":241,"cache_read_tokens":16132,"total_tokens":14660}}}'
        self.assertEqual(tokens_of({"json": "response"}, out, "")[2:], (14660, 16132))

    def test_tokens_of_codex_json_failure_goes_to_err(self):
        out = '{"type":"thread.started","thread_id":"t1"}\n{"type":"turn.failed","error":{"message":"You hit your usage limit"}}'
        answer, err, _, _ = tokens_of({}, out, "")
        self.assertEqual(answer, "")
        self.assertEqual(neural.status_of(1, answer, err), "quota")

    def test_parse_subtasks(self):
        self.assertEqual(parse_subtasks('ok {"subtasks": ["a", " ", "b", "c"]}', 2), [("a", None, []), ("b", None, [])])
        self.assertEqual(parse_subtasks('{"subtasks": [{"task": "x", "level": 3}, {"task": "y", "level": 12}]}', 4),
                         [("x", 3, []), ("y", None, [])])
        self.assertEqual(parse_subtasks("sem json", 3), [])
        self.assertEqual(parse_subtasks('{"subtasks": "não é lista"}', 3), [])

    def test_parse_subtasks_done_goes_with_the_part(self):
        plan = '{"subtasks": [{"task": "api", "done": "pytest passa"}, {"task": "web", "done": " "}]}'
        self.assertEqual(parse_subtasks(plan, 4), [("api\n\nPRONTO QUANDO: pytest passa", None, []), ("web", None, [])])

    def test_session_of_each_cli_recorded_output(self):
        d = Path(__file__).parent / "contracts"
        found = {p.parent.name: neural.session_of((p.parent / "out").read_text(encoding="utf-8") + "\n"
                                                         + (p.parent / "err").read_text(encoding="utf-8"))
                 for p in d.glob("*/*/out")}
        self.assertEqual(found, {"agy-1.5.29": "4141e84d-76d8-4117-a389-ba5f8a1db0ea",
                                 "codex-0.176.0": "01a26589-6116-7622-b7ec-a8e5678b4731",
                                 "claude-2.1.154": "71ab452a-f7cc-492a-9966-7e49a1564260",
                                 "agy-1.5.29-stream": "221e13fb-ea03-4b48-a37c-98d65cb72c0e",
                                 "codex-0.176.0-stream": "01a26590-994d-7772-9691-ec083e81457f",  # thread_id
                                 "claude-2.1.154-stream": "93316daa-3444-4279-b4ca-4c86d5737da0"})

    def test_status_blocked(self):
        self.assertEqual(status_of(0, "BLOQUEADO: qual banco de dados?", ""), "blocked")
        self.assertEqual(status_of(0, "**BLOQUEADO:** falta a senha", ""), "blocked")
        self.assertEqual(status_of(0, "feito; nada BLOQUEADO: tudo certo", ""), "ok")

    def test_parse_subtasks_dependencies(self):
        plan = ('{"subtasks": [{"task": "api", "after": []}, {"task": " "}, {"task": "web", "after": [1, 2, 4, "1"]},'
                ' {"task": "doc", "after": [4, 3, 1]}]}')
        # a vazia some e a numeração é refeita; só valem dependências de partes anteriores que existem
        self.assertEqual(parse_subtasks(plan, 4), [("api", None, []), ("web", None, [0]), ("doc", None, [0, 1])])

    def test_save_config_rejects_unknown_or_wrong_type(self):
        with self.assertRaises(ValueError):
            neural.save_config({"chave_inventada": 1})
        with self.assertRaises(ValueError):
            neural.save_config({"max_parallel": "3"})

    def test_install_skill_validates_name_and_url(self):
        with self.assertRaises(ValueError):
            neural.install_skill("../fora", "https://raw.githubusercontent.com/a/b/main/x.md")
        with self.assertRaises(ValueError):
            neural.install_skill("ok", "https://evil.example.com/x.md")

    def test_skill_text_strips_frontmatter(self):
        self.assertTrue(neural.skill_text("neural-core").startswith("- Vá direto"))

    def test_triage_only_takes_obvious_tasks(self):
        for easy in ("liste os arquivos .py", "What is in README.md?", "rode git status", "explique o que faz utils.py"):
            self.assertEqual(triage(easy), 1, easy)
        for hard in ("corrija o bug do login", "crie uma API de pagamentos", "refatore o módulo x",
                     "liste e depois\nrefaça tudo", "explique " + "x" * 200, "adicione testes", "tarefa"):
            self.assertIsNone(triage(hard), hard)

    def test_asked_level(self):
        self.assertEqual(asked_level("ESCALAR: 8 precisa de raciocínio longo"), 8)
        self.assertIsNone(asked_level("ESCALAR: grande demais"))
        self.assertIsNone(asked_level("resposta normal 8"))


class CheckClis(unittest.TestCase):
    def test_missing_and_logged_in_and_masked(self):
        import neural
        from unittest import mock
        cfg = {"warriors": {"a": {"cmd": ["nao-existe-xyz"], "check": ["x"], "install": "i", "login": "l"},
                            "b": {"cmd": [sys.executable], "check": ["x", "-c", "print('logado como eu@x.com')"]}}}
        with mock.patch.object(neural, "CONFIG", cfg):
            a, b = neural.check_clis()
        self.assertEqual((a["found"], a["ok"], a["install"]), (False, False, "i"))
        self.assertEqual((b["found"], b["ok"]), (True, True))
        self.assertIn("<e-mail>", b["detail"])
        self.assertNotIn("eu@x.com", b["detail"])


if __name__ == "__main__":
    unittest.main()
