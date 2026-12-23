use neural::{
    routing::{Capacity, Reason, Tier, route},
    store::Store,
};

/// routing.txt has the answers of the previous Neural core, which was written in Python.
/// Each line is: capacity of the three tiers, busy tier, paused tier, then the answers for levels 1 to 9.
#[test]
fn compare_routing() {
    let mut count = 0;
    for line in include_str!("routing.txt").lines() {
        let (state, answers) = line.split_once(' ').unwrap();
        let n: Vec<usize> = state.bytes().map(|b| usize::from(b - b'0')).collect();
        let tiers = std::array::from_fn(|k| Tier {
            active: u32::from(n[3] == k + 1),
            paused_until: if n[4] == k + 1 { 101.0 } else { 0.0 },
            capacity: (n[k] != 0).then_some(Capacity {
                left: if n[k] == 1 { 0.0 } else { 30.0 },
                margin: [0., -100., -12., 0., 5., 42.][n[k]],
                minutes: Some(300),
                reset: None,
            }),
        });
        for (level, expected) in (1..).zip(answers.split(' ')) {
            let answer = route(level, 100., &tiers).map_or("--".into(), |r| {
                let reason = match r.reason {
                    None => '-',
                    Some(Reason::Quota) => 'q',
                    Some(Reason::Balance) => 'b',
                    Some(Reason::Load) => 'l',
                };
                format!("{}{reason}", r.level)
            });
            assert_eq!(answer, expected, "{state}, level {level}");
            count += 1;
        }
    }
    assert_eq!(count, 31104);
}
/// A database with the schema that Neural 0.3.1 creates.
#[test]
fn history_compatibility() {
    let profile = tempfile::tempdir().unwrap();
    rusqlite::Connection::open(profile.path().join("neural.db"))
        .unwrap()
        .execute_batch(
            r#"CREATE TABLE events (seq INTEGER PRIMARY KEY AUTOINCREMENT, run TEXT, type TEXT, body TEXT NOT NULL);
            CREATE INDEX events_run ON events(run);
            CREATE TABLE queued (run TEXT PRIMARY KEY, payload TEXT NOT NULL);
            CREATE TABLE submits (key TEXT PRIMARY KEY, digest TEXT NOT NULL, ts REAL NOT NULL);
            ALTER TABLE submits ADD COLUMN run TEXT;
            PRAGMA user_version = 1;
            INSERT INTO events(run, type, body) VALUES
                ('legacy', 'task', '{"v": 1, "run": "legacy", "type": "task", "task": "test", "ts": 1.5}'),
                ('legacy', 'run_end', '{"v": 1, "run": "legacy", "type": "run_end", "status": "ok", "ts": 2.5}');"#,
        )
        .unwrap();
    let mut db = Store::open(profile.path()).unwrap();
    db.append(&serde_json::json!({"v":1,"run":"rust","type":"task","task":"Neural","ts":12.0}))
        .unwrap();
    let rows = db.events(0, 10).unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].1["run"], "legacy");
    assert_eq!(rows[2].1["task"], "Neural");
}
