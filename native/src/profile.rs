//! Portable copies of a profile, and the import of a V2 history.
use crate::{engine::Result, projects, settings, store::Store};
use rusqlite::{Connection, OpenFlags, backup::Backup};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, BufRead},
    path::{Component, Path, PathBuf},
    time::Duration,
};

const MANIFEST: &str = "neural-backup.json";
const ENTRIES: [&str; 7] = [
    "config.local.json",
    "state.json",
    "projects.json",
    "mcp-projects.json",
    "skills",
    "attachments",
    "shadow",
];

fn walk(root: &Path, path: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    let info = match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        info => info?,
    };
    if crate::review::link(&info) {
        return Err(format!("Referência externa no perfil: {}", path.display()).into());
    }
    if info.is_dir() {
        for entry in fs::read_dir(path)? {
            walk(root, &entry?.path(), files)?;
        }
    } else {
        files.push(path.strip_prefix(root)?.to_owned());
    }
    Ok(())
}
fn artifacts(root: &Path) -> Result<Vec<PathBuf>> {
    let mut files = vec![];
    for name in ENTRIES {
        walk(root, &root.join(name), &mut files)?;
    }
    Ok(files)
}
/// Existing files stay as they are. Content-addressed names make that safe for history.
fn copy_missing(from: &Path, to: &Path, files: &[PathBuf]) -> Result<()> {
    for file in files {
        let target = to.join(file);
        if !target.exists() {
            fs::create_dir_all(target.parent().ok_or("Pasta inválida")?)?;
            fs::copy(from.join(file), target)?;
        }
    }
    Ok(())
}
fn hashes(root: &Path) -> Result<BTreeMap<String, String>> {
    let mut files = artifacts(root)?;
    files.push("neural.db".into());
    files
        .iter()
        .map(|file| {
            let mut hash = Sha256::new();
            io::copy(&mut fs::File::open(root.join(file))?, &mut hash)?;
            Ok((
                file.to_string_lossy().replace('\\', "/"),
                format!("{:x}", hash.finalize()),
            ))
        })
        .collect()
}
fn intact(db: &Connection) -> Result<()> {
    let state: String = db.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if state != "ok" {
        return Err("Banco corrompido".into());
    }
    Ok(())
}
/// Includes pages still in the write-ahead log.
fn copy_db(from: &Path, to: &Path) -> Result<()> {
    let source = Connection::open_with_flags(from, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    source.busy_timeout(Duration::from_secs(30))?;
    let mut target = Connection::open(to)?;
    Backup::new(&source, &mut target)?.run_to_completion(1000, Duration::ZERO, None)?;
    // A single file is easier to move and to hash than a database with a separate log.
    target.pragma_update(None, "journal_mode", "DELETE")?;
    intact(&target)
}
fn stage(source: &Path, target: &Path) -> Result<tempfile::TempDir> {
    let parent = target
        .parent()
        .filter(|_| target.is_absolute())
        .ok_or("Escolha uma pasta nova")?;
    fs::create_dir_all(parent)?;
    if fs::symlink_metadata(target).is_ok()
        || dunce::canonicalize(parent)?.starts_with(dunce::canonicalize(source)?)
    {
        return Err("Escolha uma pasta nova fora do perfil de origem".into());
    }
    Ok(tempfile::tempdir_in(parent)?)
}
pub fn export(home: &Path, target: &Path) -> Result<()> {
    if !home.join("neural.db").is_file() {
        return Err("Perfil sem histórico".into());
    }
    let temp = stage(home, target)?;
    let mut db = Store::open(home)?;
    // The write lock stops new events while the files are copied.
    let guard = db
        .connection()
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let busy: bool = guard.query_row("SELECT EXISTS(SELECT 1 FROM queued) OR EXISTS(SELECT 1 FROM events a WHERE a.type IN ('task','plan_start') AND NOT EXISTS (SELECT 1 FROM events b WHERE b.run=a.run AND b.type IN ('run_end','plan_end')))", [], |r| r.get(0))?;
    if busy {
        return Err("Conclua as execuções pendentes antes de exportar".into());
    }
    let out = temp.path().join("profile");
    fs::create_dir(&out)?;
    copy_db(&home.join("neural.db"), &out.join("neural.db"))?;
    copy_missing(home, &out, &artifacts(home)?)?;
    let manifest = json!({"format":1,"schema":1,"sha256":hashes(&out)?});
    fs::write(out.join(MANIFEST), serde_json::to_vec_pretty(&manifest)?)?;
    fs::rename(out, target)?;
    Ok(())
}
pub fn restore(backup: &Path, target: &Path) -> Result<()> {
    let info: Value = serde_json::from_slice(&fs::read(backup.join(MANIFEST))?)?;
    let expected: BTreeMap<String, String> =
        serde_json::from_value(info["sha256"].clone()).map_err(|_| "Cópia incompatível")?;
    if info["format"] != 1 || !expected.contains_key("neural.db") {
        return Err("Cópia incompatível".into());
    }
    let temp = stage(backup, target)?;
    let out = temp.path().join("profile");
    for name in expected.keys() {
        let name = Path::new(name);
        if !name.components().all(|c| matches!(c, Component::Normal(_)))
            || crate::review::link(&fs::symlink_metadata(backup.join(name))?)
        {
            return Err("Cópia incompatível".into());
        }
        let file = out.join(name);
        fs::create_dir_all(file.parent().ok_or("Cópia incompatível")?)?;
        fs::copy(backup.join(name), file)?;
    }
    if hashes(&out)? != expected {
        return Err("Cópia alterada ou incompleta".into());
    }
    intact(&Connection::open_with_flags(
        out.join("neural.db"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?)?;
    fs::rename(out, target)?;
    Ok(())
}

/// V2 profiles on this computer, most recently used first.
pub fn legacy() -> Vec<PathBuf> {
    let Some(root) = std::env::var_os("APPDATA").map(PathBuf::from) else {
        return vec![];
    };
    let mut found: Vec<_> = ["Neural", "Neural UI Preview 2", "Neural MCP Preview"]
        .iter()
        .map(|n| root.join(n))
        .filter_map(|p| {
            let used = fs::metadata(p.join("neural.db")).ok()?.modified().ok()?;
            Some((used, p))
        })
        .collect();
    found.sort_by(|a, b| b.cmp(a));
    found.into_iter().map(|(_, p)| p).collect()
}
/// Adds runs that are not here yet, so repeating the import is harmless.
/// The source is only read. Returns how many conversations and plans were added.
pub fn import(source: &Path, home: &Path) -> Result<usize> {
    let (source, home) = (dunce::canonicalize(source)?, dunce::canonicalize(home)?);
    if source == home {
        return Err("Escolha o perfil da versão anterior".into());
    }
    let old = source.join("neural.db");
    let lines = source.join("events.jsonl");
    if !old.is_file() && !lines.is_file() {
        return Err("Nenhum histórico do Neural nesta pasta".into());
    }
    let temp = tempfile::tempdir()?;
    let copy = temp.path().join("import.db");
    if old.is_file() {
        copy_db(&old, &copy)?;
    }
    let mut data = Connection::open(&copy)?;
    let version: i64 = data.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if version > 1 {
        return Err("Banco criado por uma versão mais nova do Neural".into());
    }
    data.execute_batch("CREATE TABLE IF NOT EXISTS events(seq INTEGER PRIMARY KEY AUTOINCREMENT,run TEXT,type TEXT,body TEXT NOT NULL)")?;
    let empty: bool =
        data.query_row("SELECT NOT EXISTS(SELECT 1 FROM events)", [], |r| r.get(0))?;
    if empty && lines.is_file() {
        let tx = data.transaction()?;
        for line in io::BufReader::new(fs::File::open(lines)?).split(b'\n') {
            // An interrupted write leaves a cut line.
            if let Ok(e) = serde_json::from_slice::<Value>(&line?)
                && e.is_object()
            {
                tx.execute(
                    "INSERT INTO events(run,type,body) VALUES (?,?,?)",
                    (
                        e["run"].as_str().unwrap_or(""),
                        e["type"].as_str().unwrap_or(""),
                        e.to_string(),
                    ),
                )?;
            }
        }
        tx.commit()?;
    }
    // Close interrupted runs in the copy, never the ones running in this profile.
    crate::store::close_orphans(&mut data, crate::engine::now())?;
    drop(data);
    // Files first: an event must never point to an attachment or revision that is missing.
    let files: Vec<_> = artifacts(&source)?
        .into_iter()
        .filter(|f| {
            f.starts_with("attachments") || f.starts_with("shadow") || f.starts_with("skills")
        })
        .filter(|f| !(f.starts_with("shadow") && f.extension().is_some_and(|e| e == "lock")))
        .collect();
    copy_missing(&source, &home, &files)?;
    let mut db = Store::open(&home)?;
    let conn = db.connection();
    conn.execute("ATTACH ? AS old", [copy.to_string_lossy()])?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    tx.execute_batch("CREATE TEMP TABLE fresh AS SELECT DISTINCT run FROM old.events WHERE run<>'' AND run NOT IN (SELECT run FROM main.events WHERE run IS NOT NULL)")?;
    let added: i64 = tx.query_row("SELECT count(DISTINCT run) FROM old.events WHERE type IN ('task','plan_start') AND json_extract(body,'$.parent') IS NULL AND run IN (SELECT run FROM fresh)", [], |r| r.get(0))?;
    tx.execute("INSERT INTO main.events(run,type,body) SELECT run,type,body FROM old.events WHERE run IN (SELECT run FROM fresh) ORDER BY seq", [])?;
    tx.execute_batch("DROP TABLE fresh")?;
    tx.commit()?;
    conn.execute("DETACH old", [])?;
    let own = source.join("config.local.json");
    if own.is_file() && !home.join("config.local.json").exists() {
        settings::save(&home, &serde_json::from_slice(&fs::read(own)?)?)?;
    }
    projects::Projects::merge(&source, &home)?;
    Ok(added as usize)
}
