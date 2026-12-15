import json
import unittest
import tempfile
from pathlib import Path
from unittest import mock

import plan_usage


class PlanUsage(unittest.TestCase):
    def test_claude_menu_requires_builtin_usage_command(self):
        self.assertTrue(plan_usage.usage_menu("/usage   Show session cost, plan usage, and activity stats"))
        for text in ("Trust this folder?", "/usage", "/usage-credits Configure usage credits"):
            self.assertFalse(plan_usage.usage_menu(text))

    def test_claude_background_refresh_is_throttled_and_uses_cache_on_failure(self):
        data = dict(checked=999, windows=[dict(minutes=300, reset=1100, left=80)])
        with mock.patch.object(plan_usage, "_claude_next", 0), mock.patch("sys.platform", "win32"), \
                mock.patch("shutil.which", return_value="claude.exe"), mock.patch("time.time", return_value=1000) as clock, \
                mock.patch.object(plan_usage, "read_statusline", return_value=data), \
                mock.patch.object(plan_usage, "refresh_claude", side_effect=OSError) as refresh:
            self.assertFalse(plan_usage.claude_balance("test-fake", {}, None)["windows"])
            refresh.assert_not_called()
            for _ in range(3):
                self.assertEqual(plan_usage.claude_balance("claude", {}, None), data)
            refresh.assert_called_once()
            clock.return_value = 1029
            plan_usage.claude_balance("claude", {}, None)
            self.assertEqual(refresh.call_count, 1)
            clock.return_value = 1030
            plan_usage.claude_balance("claude", {}, None)
            self.assertEqual(refresh.call_count, 2)

    def test_agy_groups_and_real_reset(self):
        data = {"command": {"data": {"groups": [{"name": "Gemini", "buckets": [
            {"window": "5h", "remaining_fraction": .25, "reset_time": "2026-01-01T00:00:00Z"},
            {"window": "weekly", "remaining_fraction": 0}]}]}}}
        first, second = plan_usage.agy(data)
        self.assertEqual(first, dict(group="Gemini", minutes=300, left=25, reset=1767225600))
        self.assertEqual(second, dict(group="Gemini", minutes=10080, left=0, reset=None))

    def test_codex_uses_provider_windows_and_multiple_pools(self):
        rows = plan_usage.codex({"rateLimitsByLimitId": {
            "codex": {"primary": {"usedPercent": 40, "windowDurationMins": 240},
                      "secondary": {"usedPercent": 85, "windowDurationMins": 10080}},
            "other": {"primary": {"usedPercent": None}}}})
        self.assertEqual([(r["minutes"], r["left"]) for r in rows], [(240, 60), (10080, 15), (None, None)])
        self.assertEqual(plan_usage.codex({"rateLimits": {"primary": {"usedPercent": 0}}})[0]["left"], 100)

    def test_claude_allowed_does_not_mean_full_balance(self):
        info = {"rateLimitType": "five_hour", "resetsAt": 1800000000, "status": "allowed"}
        event = {"type": "rate_limit_event", "rate_limit_info": info}
        self.assertEqual(plan_usage.claude(json.dumps(event)), dict(group="", minutes=300, left=None, reset=1800000000))
        info.update(utilization=.75, rateLimitType="seven_day")
        self.assertEqual(plan_usage.claude(json.dumps(event))["left"], 25)
        self.assertIsNone(plan_usage.claude("invalid"))
        self.assertIsNone(plan_usage.claude('{"type":"assistant"}'))

    def test_statusline_shows_remaining_time_and_drops_expired_windows(self):
        rows = [plan_usage.window("", 300, 75, 10000 + 3660),
                plan_usage.window("", 10080, 28, 10000 + 2 * 86400 + 30)]
        text = plan_usage.format_statusline(rows, 10000)
        self.assertIn("5h: 75.0% livre · renova em 1h 01m", text)
        self.assertIn("Semanal: 28.0% livre · renova em 2d 0h 01m", text)
        self.assertNotIn("5h:", plan_usage.format_statusline(rows, 13660))

    def test_statusline_records_only_quota_fields_and_expires(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            data = {"transcript_path": "private", "rate_limits": {
                "five_hour": {"used_percentage": 9, "resets_at": 1800000000},
                "seven_day": {"used_percentage": 100, "resets_at": 1800000001}}}
            plan_usage.save_statusline(data, folder)
            plan_usage.save_statusline({}, folder)
            self.assertNotIn("private", (folder / "claude-limits.json").read_text())
            self.assertEqual([w["left"] for w in plan_usage.read_statusline(folder)["windows"]], [91, 0])
            with mock.patch("time.time", return_value=9999999999):
                self.assertFalse(plan_usage.read_statusline(folder)["windows"])

    def test_query_is_cached_and_does_not_run_custom_executables(self):
        with mock.patch.dict(plan_usage._cache, clear=True), mock.patch("shutil.which", return_value="codex"), \
                mock.patch.object(plan_usage, "codex_read", return_value=[]) as reader:
            for _ in range(2):
                plan_usage.read("chatgpt", "codex", {}, None)
            reader.assert_called_once()
            with mock.patch("subprocess.run") as run:
                plan_usage.read("gemini", "test-fake", {}, None)
                run.assert_not_called()


class Capacity(unittest.TestCase):
    def test_tightest_window_and_reset(self):
        rows = [plan_usage.window("Claude and GPT models", 300, 0, 2000),
                plan_usage.window("Gemini Models", 300, 15, 1100),
                plan_usage.window("Gemini Models", 10080, 21, 600000)]
        with mock.patch.dict(plan_usage._cache, gemini=dict(checked=1000, windows=rows)):
            self.assertLess(plan_usage.capacity("gemini", "agy", 1000)["margin"], 0)
            rows.pop()
            self.assertGreater(plan_usage.capacity("gemini", "agy", 1000)["margin"], 0)
            self.assertIsNone(plan_usage.capacity("gemini", "agy", 1101))
            self.assertIsNone(plan_usage.capacity("gemini", "agy", 1200))
            self.assertIsNone(plan_usage.capacity("gemini", "custom", 1000))
