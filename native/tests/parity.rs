use neural::routing::{Capacity, Route, Tier, route};
use std::process::Command;

#[test]
#[ignore = "cross-check against the legacy core with Python"]
fn compare_routing() {
    let reference=Command::new("python").current_dir("..").env("NEURAL_HOME","native/target/test-profile")
    .args(["-B","-c",r#"
import itertools, neural, json
names=[t["warrior"] for t in neural.CONFIG["tiers"]]
for ids in itertools.product(range(6),repeat=3):
    caps={}
    for n,i in zip(names,ids):
        caps[n]=None if i==0 else dict(left=0 if i==1 else 30,margin=[0,-100,-12,0,5,42][i],minutes=300,reset=None)
    for busy in range(4):
        neural._inflight.clear()
        if busy: neural._inflight[names[busy-1]]=1
        for pause in range(4):
            cooldown={names[pause-1]:101} if pause else {}
            for level in range(1,10):
                target,detail=neural.route_level(level,cooldown,100,caps)
                print(json.dumps([ids,busy,pause,level,dict(level=target,reason=detail and detail["reason"]) if target else None]))
"#]).output().unwrap();
    assert!(
        reference.status.success(),
        "{}",
        String::from_utf8_lossy(&reference.stderr)
    );
    let mut count = 0;
    for row in reference
        .stdout
        .split(|&v| v == b'\n')
        .filter(|r| !r.is_empty())
    {
        let (ids, busy, pause, level, expected): ([usize; 3], usize, usize, u8, Option<Route>) =
            serde_json::from_slice(row).unwrap();
        let tiers = std::array::from_fn(|k| {
            let i = ids[k];
            Tier {
                active: u32::from(busy == k + 1),
                paused_until: if pause == k + 1 { 101.0 } else { 0.0 },
                capacity: (i != 0).then_some(Capacity {
                    left: if i == 1 { 0.0 } else { 30.0 },
                    margin: [0., -100., -12., 0., 5., 42.][i],
                    minutes: Some(300),
                    reset: None,
                }),
            }
        });
        assert_eq!(
            route(level, 100., &tiers),
            expected,
            "{tiers:?}, level {level}"
        );
        count += 1;
    }
    assert_eq!(count, 31104);
}
#[test]
#[ignore = "cross-check V2 SQLite schema with Python"]
fn history_compatibility() {
    use neural::store::Store;
    let profile = tempfile::tempdir().unwrap();
    let legacy = |script: &str| {
        let result = Command::new("python")
            .current_dir("..")
            .env("NEURAL_HOME", profile.path())
            .args(["-B", "-c", script])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    };
    legacy(
        "import neural; neural._ctx.run='legacy'; neural.emit('task',task='test'); neural.emit('run_end',status='ok')",
    );
    let mut db = Store::open(profile.path()).unwrap();
    let rows = db.events(0, 10).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].1["run"], "legacy");
    db.append(&serde_json::json!({"v":1,"run":"rust","type":"task","task":"Neural","ts":12.0}))
        .unwrap();
    drop(db);
    legacy(
        "import neural,json; db=neural.sqlite3.connect(neural.DB); assert json.loads(db.execute('SELECT body FROM events WHERE run=?',('rust',)).fetchone()[0])['task']=='Neural'",
    );
}
