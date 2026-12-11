import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from neural import agent_for, next_level, parse_level, status_of, tokens_of


class Units(unittest.TestCase):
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
        self.assertEqual(tokens_of({"json": "result"}, claude, ""), ("pong", "", 23089))
        agy = '{"status": "ERROR", "response": "", "error": "quota exceeded", "usage": {"total_tokens": 7}}'
        self.assertEqual(tokens_of({"json": "response"}, agy, ""), ("", "quota exceeded", 7))
        codex_err = "codex\npong\ntokens used\n6,587"
        self.assertEqual(tokens_of({}, "pong", codex_err), ("pong", codex_err, 6587))
        self.assertEqual(tokens_of({"json": "result"}, "crash antes do json", ""), ("crash antes do json", "", None))


if __name__ == "__main__":
    unittest.main()
