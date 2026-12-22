use neural::{review::Shadow, store::Store};
use serde_json::json;
use std::{fs, process::Command, sync::atomic::AtomicBool};

#[test]
fn restore_without_touching_the_project_index() {
    let temp = tempfile::tempdir().unwrap();
    let cwd = temp.path().join("projeto com espaços");
    let home = temp.path().join("profile");
    fs::create_dir(&cwd).unwrap();
    let git = |args: &[&str]| {
        assert!(
            Command::new("git")
                .args(args)
                .current_dir(&cwd)
                .status()
                .unwrap()
                .success()
        )
    };
    git(&["init", "-q"]);
    let write = |name: &str, bytes: &[u8]| fs::write(cwd.join(name), bytes).unwrap();
    write("a [1].txt", b"staged");
    git(&["add", "-A"]);
    let index = fs::read(cwd.join(".git/index")).unwrap();
    write("a [1].txt", b"before\r\n");
    write(".gitignore", b"ignored\n");
    write("b.txt", b"before");
    write("image.bin", &[0, 23, 255]);
    write("gone.txt", b"before");
    let mut db = Store::open(&home).unwrap();
    let shadow = Shadow::new(&home, &cwd).unwrap();
    let lock = shadow.lock(&AtomicBool::new(false)).unwrap();
    let before = shadow.snapshot().unwrap();
    write("a [1].txt", b"after\n");
    write("b.txt", b"after");
    write("image.bin", &[0, 86, 1]);
    write("novo.txt", b"new");
    write("later.txt", b"new");
    write("ignored", b"not tracked");
    fs::remove_file(cwd.join("gone.txt")).unwrap();
    let after = shadow.snapshot().unwrap();
    let rev = shadow.changes(&before, &after).unwrap();
    assert_eq!(rev.files.len(), 6);
    assert!(
        rev.files
            .iter()
            .any(|f| f.path == "image.bin" && f.add.is_none())
    );
    let diff = shadow.diff(&rev, 0, 1).unwrap();
    assert!(diff.contains("+after") && !diff.contains("b.txt"));
    assert!(shadow.diff(&rev, 0, 0).is_err());
    assert!(shadow.diff(&rev, 6, 1).is_err());
    db.append(&json!({"run":"r","type":"task","cwd":cwd}))
        .unwrap();
    let mut event = rev.event();
    event["run"] = json!("r");
    db.append(&event).unwrap();
    drop(lock);
    assert!(shadow.keep(&mut db, "r", &before).is_err());
    shadow.keep(&mut db, "r", &after).unwrap();
    shadow.keep(&mut db, "r", &after).unwrap();
    assert_eq!(db.run("r").unwrap().len(), 3);
    write("b.txt", b"user");
    write("later.txt", b"user");
    let undone = shadow.undo(&mut db, "r", &after).unwrap();
    assert_eq!(undone["kept"], json!(["b.txt", "later.txt"]), "{undone}");
    assert_eq!(undone["errors"], json!([]));
    assert_eq!(fs::read(cwd.join("a [1].txt")).unwrap(), b"before\r\n");
    assert_eq!(fs::read(cwd.join("gone.txt")).unwrap(), b"before");
    assert_eq!(fs::read(cwd.join("b.txt")).unwrap(), b"user");
    assert_eq!(fs::read(cwd.join("later.txt")).unwrap(), b"user");
    assert_eq!(fs::read(cwd.join("image.bin")).unwrap(), [0, 23, 255]);
    assert!(!cwd.join("novo.txt").exists());
    assert!(cwd.join("ignored").exists());
    assert_eq!(fs::read(cwd.join(".git/index")).unwrap(), index);
    assert!(shadow.undo(&mut db, "r", &after).is_err());
    assert!(shadow.keep(&mut db, "r", &after).is_err());
}
#[test]
fn cannot_replay_changes_in_another_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let mut db = Store::open(&tmp.path().join("profile")).unwrap();
    let dir = tmp.path().join("other");
    fs::create_dir(&dir).unwrap();
    let shadow = Shadow::new(&tmp.path().join("profile"), &dir).unwrap();
    db.append(&json!({"run":"r","type":"task","cwd":tmp.path()}))
        .unwrap();
    assert!(shadow.undo(&mut db, "r", "fake").is_err());
    assert!(shadow.changes("--help", "HEAD").is_err());
}
