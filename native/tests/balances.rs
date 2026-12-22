use neural::{
    cli,
    engine::Engine,
    store::Store,
    usage::{self, Book, Sample, State, window},
};
use serde_json::json;

#[test]
fn each_provider_keeps_its_units_and_groups() {
    let rows = usage::agy(
        &json!({"command":{"data":{"groups":[{"name":"Gemini Models","buckets":[{"window":"5h","remaining_fraction":0.25,"reset_time":"2026-01-01T02:00:00+02:00"},{"window":"weekly","remaining_fraction":2.0}]}]}}}),
    );
    assert_eq!(rows[0].left, Some(25.));
    assert_eq!(rows[0].reset, Some(1767225600.));
    assert_eq!(rows[1].left, None);
    let rows = usage::codex(
        &json!({"rateLimitsByLimitId":{"codex":{"primary":{"usedPercent":32,"windowDurationMins":300},"secondary":{"usedPercent":99,"windowDurationMins":10080}}}}),
    );
    assert_eq!((rows[0].left, rows[1].left), (Some(68.), Some(1.)));
    assert_eq!(rows[1].minutes, Some(10080));
}

#[test]
fn preview_and_dispatch_ignore_stale_or_unrelated_quota() {
    let e = Engine::new(Default::default(), cli::defaults());
    let mut b = e.usage.lock().unwrap();
    for (name, group, left) in [
        ("gemini", "Gemini Models", 0.),
        ("chatgpt", "codex", 92.),
        ("claude", "", 50.),
    ] {
        b.merge(
            name,
            Sample {
                checked: 1000.,
                windows: vec![
                    window(group, Some(300), Some(left), &json!(17000)),
                    window("extra", Some(300), Some(0.), &json!(17000)),
                ],
            },
        );
    }
    drop(b);
    let p = e.preview(1100.);
    assert_eq!(p.states, [State::Empty, State::Priority, State::Available]);
    assert_eq!(p.routes[0].as_ref().unwrap().level, 4);
    assert_eq!(
        e.preview(1150.).states,
        [State::Unknown, State::Unknown, State::Available]
    );
    assert_eq!(e.preview(1900.).states, [State::Unknown; 3]);
    assert_eq!(e.usage.lock().unwrap().rows("gemini").len(), 2);
}

#[test]
fn partial_stream_cannot_refresh_old_percentage() {
    let mut b = Book::default();
    let w = window("", Some(300), Some(40.), &json!(5000));
    b.merge(
        "claude",
        Sample {
            checked: 100.,
            windows: vec![w],
        },
    );
    b.merge(
        "claude",
        Sample {
            checked: 150.,
            windows: vec![],
        },
    );
    let mut event = json!({"type":"plan_usage","warrior":"claude","window":{"group":"","minutes":300,"reset":5000,"left":null}});
    b.observe(&event, 200.);
    assert_eq!(b.rows("claude")[0].0, 100.);
    event["window"]["left"] = json!(38.);
    b.observe(&event, 250.);
    assert_eq!(b.rows("claude")[0].1.left, Some(38.));
    event["window"]["reset"] = json!(18000);
    event["window"]["left"] = json!(null);
    b.observe(&event, 300.);
    assert_eq!(b.rows("claude")[0].1.left, None);
}

#[test]
fn ledger_counts_only_verified_completed_attempts() {
    let tmp = tempfile::tempdir().unwrap();
    let mut db = Store::open(tmp.path()).unwrap();
    for mut v in [
        json!({"type":"result","tokens":100,"attempt":1}),
        json!({"type":"result","tokens":25,"attempt":2}),
        json!({"type":"verify","ok":true,"attempt":2}),
        json!({"type":"run_end","tokens":125,"status":"ok"}),
    ] {
        v["ts"] = json!(1000);
        v["run"] = json!("r");
        v["warrior"] = json!("claude");
        db.append(&v).unwrap();
    }
    assert_eq!(db.daily_usage(1200.).unwrap()["claude"], (Some(125), 2, 1));
    assert!(db.daily_usage(88000.).unwrap().is_empty());
}
