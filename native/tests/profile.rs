use neural::{profile, store::Store};
use serde_json::json;
use std::fs;

#[test]
fn export_and_restore_check_every_file() {
    let temp = tempfile::tempdir().unwrap();
    let at = |name: &str| temp.path().join(name);
    let home = at("perfil");
    let mut db = Store::open(&home).unwrap();
    db.append(&json!({"run":"a","type":"task","task":"Olá"}))
        .unwrap();
    fs::create_dir_all(home.join("attachments/x")).unwrap();
    fs::write(home.join("attachments/x/nota.txt"), "anexo").unwrap();
    assert!(
        profile::export(&home, &at("cópia")).is_err(),
        "a run is still open"
    );
    db.append(&json!({"run":"a","type":"run_end","status":"ok"}))
        .unwrap();
    assert!(profile::export(&home, &home.join("dentro")).is_err());
    profile::export(&home, &at("cópia")).unwrap();
    assert!(
        profile::export(&home, &at("cópia")).is_err(),
        "never replaces a folder"
    );
    profile::restore(&at("cópia"), &at("novo")).unwrap();
    assert_eq!(Store::open(&at("novo")).unwrap().run("a").unwrap().len(), 2);
    assert_eq!(
        fs::read_to_string(at("novo/attachments/x/nota.txt")).unwrap(),
        "anexo"
    );
    fs::write(at("cópia/attachments/x/nota.txt"), "outro").unwrap();
    assert!(profile::restore(&at("cópia"), &at("outro")).is_err());
    assert!(!at("outro").exists());
}
#[test]
fn import_reads_the_old_profile_and_can_repeat() {
    let temp = tempfile::tempdir().unwrap();
    let (old, home) = (temp.path().join("v2"), temp.path().join("rust"));
    let mut source = Store::open(&old).unwrap();
    for e in [
        json!({"run":"a","type":"task","task":"Antiga","cwd":"C:\\x"}),
        json!({"run":"a","type":"run_end","status":"ok"}),
        json!({"run":"b","type":"plan_start","task":"Aberta"}),
    ] {
        source.append(&e).unwrap();
    }
    fs::create_dir_all(old.join("shadow/abc/objects")).unwrap();
    fs::write(old.join("shadow/abc/objects/1"), "git").unwrap();
    fs::write(old.join("config.local.json"), r#"{"max_parallel":2}"#).unwrap();
    let mut own = Store::open(&home).unwrap();
    own.append(&json!({"run":"live","type":"task","task":"Nova"}))
        .unwrap();
    assert_eq!(profile::import(&old, &home).unwrap(), 2);
    assert_eq!(profile::import(&old, &home).unwrap(), 0);
    assert_eq!(own.run("a").unwrap().len(), 2);
    assert_eq!(own.run("b").unwrap()[1]["status"], "interrupted");
    assert_eq!(
        own.run("live").unwrap().len(),
        1,
        "running tasks are untouched"
    );
    assert_eq!(source.run("b").unwrap().len(), 1, "the source is read only");
    assert!(home.join("shadow/abc/objects/1").is_file());
    assert_eq!(neural::settings::load(&home).unwrap()["max_parallel"], 2);
    let lines = temp.path().join("antigo");
    fs::create_dir(&lines).unwrap();
    fs::write(
        lines.join("events.jsonl"),
        "{\"run\":\"j\",\"type\":\"task\",\"task\":\"x\"}\n{\"cort",
    )
    .unwrap();
    assert_eq!(profile::import(&lines, &home).unwrap(), 1);
    assert!(profile::import(&home, &home).is_err());
}
