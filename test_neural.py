from neural import agent_for, needs_escalation, next_level, parse_level

assert [next_level(n) for n in (1, 3, 4, 6, 7, 9)] == [4, 4, 7, 7, 10, 10]

assert parse_level('{"level": 7, "reason": "x"}') == 7
assert parse_level('```json\n{"level":"3"}\n```') == 3
assert parse_level("sem json") is None
assert parse_level('{"level": 0}') is None
assert [agent_for(n)[0]["warrior"] for n in (1, 3, 4, 6, 7, 9)] == ["gemini"] * 2 + ["chatgpt"] * 2 + ["claude"] * 2
assert agent_for(1)[1]["name"] == "Hydrogen" and agent_for(3)[1]["name"] == "Neon" and agent_for(9)[1]["name"] == "Opus"
assert needs_escalation(0, "ESCALAR: grande demais") and needs_escalation(1, "ok") and not needs_escalation(0, "feito")
print("ok")
