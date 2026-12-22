use neural::{cli, protocol};
use std::{fs, path::Path};
#[test]
fn provider_recordings() {
    let config = cli::defaults();
    for (name, version, tokens, cached) in [
        ("gemini", "agy-1.5.29", 10047, 0),
        ("chatgpt", "codex-0.176.0", 4347, 0),
        ("claude", "claude-2.1.154", 13492, 0),
        ("gemini", "agy-1.5.29-stream", 14660, 16132),
        ("chatgpt", "codex-0.176.0-stream", 4690, 27776),
        ("claude", "claude-2.1.154-stream", 6141, 21570),
    ] {
        let dir = Path::new("../tests/contracts").join(name).join(version);
        let out = fs::read_to_string(dir.join("out")).unwrap();
        let err = fs::read_to_string(dir.join("err")).unwrap();
        let reply = protocol::decode(&config["warriors"][name], true, &out, &err);
        assert_eq!(reply.status, "ok", "{version}");
        assert_eq!(
            (reply.tokens, reply.cached),
            (Some(tokens), cached),
            "{version}"
        );
        if !version.ends_with("-stream") {
            assert_eq!(reply.text, "pong");
            continue;
        }
        assert_eq!(reply.text, "ok");
        let mut actions = Vec::new();
        for line in out.lines() {
            protocol::live(line, |e| {
                if e["type"] == "action" {
                    actions.push(e)
                }
            });
        }
        let tools: Vec<_> = actions
            .iter()
            .map(|a| a["tool"].as_str().unwrap())
            .collect();
        match name {
            "gemini" => assert_eq!(tools, ["write_file", "read_file"]),
            "claude" => assert_eq!(tools, ["Write", "Read"]),
            _ => {
                assert_eq!(tools, ["command"]);
                assert!(
                    actions[0]["target"]
                        .as_str()
                        .unwrap()
                        .starts_with("Set-Content -LiteralPath 'nota.txt'")
                );
                continue;
            }
        }
        assert!(actions.iter().all(|a| a["target"] == "nota.txt"));
    }
}
