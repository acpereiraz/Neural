"""D-02: saída real gravada de cada CLI (um "pong"). Uma versão nova que muda o formato quebra aqui, não o usuário.
Para gravar uma versão nova: rode o pong, salve em tests/contracts/<ia>/<cli-versão>/{out,err} e ponha o esperado abaixo."""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import neural  # noqa: E402

DIR = Path(__file__).parent / "contracts"
# tokens novos e de cache medidos na gravação
EXPECTED = {"agy-1.5.29": (10047, 0), "codex-0.176.0": (4347, 0), "claude-2.1.154": (13492, 0),
            # streaming (S-01): "crie nota.txt com oi, leia e responda ok"
            "agy-1.5.29-stream": (14660, 16132), "codex-0.176.0-stream": (4690, 27776),
            "claude-2.1.154-stream": (6141, 21570)}
ACTIONS = {"agy-1.5.29-stream": [("write_file", "nota.txt"), ("read_file", "nota.txt")],
           "claude-2.1.154-stream": [("Write", "nota.txt"), ("Read", "nota.txt")]}


class Contracts(unittest.TestCase):
    def test_every_recorded_cli_output_parses(self):
        seen = set()
        for d in sorted(DIR.glob("*/*")):
            with self.subTest(d.relative_to(DIR).as_posix()):
                out, err = ((d / k).read_text(encoding="utf-8").strip() for k in ("out", "err"))
                answer, err, tokens, cached = neural.tokens_of(neural.CONFIG["warriors"][d.parent.name], out, err)
                self.assertEqual(answer.strip(), "ok" if d.name.endswith("-stream") else "pong")
                acts = [x for line in out.splitlines() for x in neural.actions_of(line)]
                if d.name in ACTIONS:
                    self.assertEqual(acts, ACTIONS[d.name])
                elif d.name.endswith("-stream"):  # codex: o comando do PowerShell sem o caminho do executável
                    self.assertEqual([k for k, _ in acts], ["command"])
                    self.assertTrue(acts[0][1].startswith("Set-Content -LiteralPath 'nota.txt'"))
                self.assertEqual(neural.status_of(0, answer, err), "ok")
                self.assertEqual((tokens, cached), EXPECTED[d.name])
                seen.add(d.parent.name)
        self.assertEqual(seen, set(neural.CONFIG["warriors"]))  # as três IAs têm amostra

    def test_version_is_read_from_the_cli(self):
        from unittest import mock
        neural.cli_version.cache_clear()
        self.addCleanup(neural.cli_version.cache_clear)
        run = mock.Mock(return_value=mock.Mock(stdout="codex-cli 0.176.0\n", stderr=""))
        with mock.patch.object(neural.subprocess, "run", run), mock.patch.object(neural.shutil, "which", return_value="x"):
            self.assertEqual(neural.cli_version("chatgpt"), "0.176.0")
            neural.cli_version("chatgpt")
        self.assertEqual(run.call_count, 1)  # uma vez por processo
        self.assertIsNone(neural.cli_version("nao-existe"))


if __name__ == "__main__":
    unittest.main()
