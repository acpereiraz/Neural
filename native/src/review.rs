//! Git trees live under the Neural profile, outside the user's checkout.
use crate::{
    cli,
    engine::{Result, now},
    store::Store,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Component, Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

#[derive(Debug, Serialize, Deserialize, PartialEq, Clone)]
pub struct Change {
    pub path: String,
    pub add: Option<u64>,
    pub del: Option<u64>,
}
#[derive(Debug, Serialize, Deserialize, PartialEq, Clone)]
pub struct Revision {
    pub before: String,
    pub after: String,
    pub files: Vec<Change>,
}
impl Revision {
    pub fn event(&self) -> Value {
        json!({"type":"changes","before":self.before,"after":self.after,"files":self.files})
    }
}

pub struct Shadow {
    root: PathBuf,
    repo: PathBuf,
    profile: PathBuf,
}

fn oid(id: &str) -> Result<&str> {
    if !matches!(id.len(), 40 | 64) || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err("Identificador de revisão inválido".into());
    }
    Ok(id)
}
fn safe_name(path: &str) -> bool {
    !path.is_empty()
        && !path.contains([':', '\\', '\0'])
        && Path::new(path)
            .components()
            .all(|c| matches!(c,Component::Normal(s) if !s.eq_ignore_ascii_case(".git")))
}
fn link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.is_symlink()
    }
}
impl Shadow {
    pub fn new(profile: &Path, folder: &Path) -> Result<Self> {
        let root = dunce::canonicalize(folder)?;
        let profile = dunce::canonicalize(profile)?;
        if profile.starts_with(&root) || root.starts_with(&profile) {
            return Err("Selecione uma pasta fora do perfil do Neural".into());
        }
        let key = format!(
            "{:x}",
            Sha256::digest(root.to_string_lossy().to_lowercase().as_bytes())
        );
        let repo = profile.join("shadow").join(&key[..16]);
        Ok(Self {
            root,
            repo,
            profile,
        })
    }
    pub fn lock(&self, cancel: &AtomicBool) -> Result<File> {
        let locks = self.profile.join("locks");
        fs::create_dir_all(&locks)?;
        let f = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(locks.join(self.repo.file_name().unwrap()))?;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(io::Error::from(io::ErrorKind::Interrupted).into());
            }
            match f.try_lock() {
                Ok(()) => return Ok(f),
                Err(std::fs::TryLockError::WouldBlock) => {
                    std::thread::sleep(Duration::from_millis(50))
                }
                Err(std::fs::TryLockError::Error(e)) => return Err(e.into()),
            }
        }
    }
    fn command(&self) -> Result<Command> {
        let mut cmd = cli::command("git")?;
        for (key, _) in std::env::vars_os() {
            if key
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("GIT_")
            {
                cmd.env_remove(key);
            }
        }
        cmd.current_dir(&self.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env(
                "GIT_CONFIG_GLOBAL",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            )
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_LITERAL_PATHSPECS", "1")
            .arg(format!("--git-dir={}", self.repo.display()))
            .arg(format!("--work-tree={}", self.root.display()))
            .args([
                "-c",
                "core.autocrlf=false",
                "-c",
                "core.safecrlf=false",
                "-c",
                "gc.auto=0",
                "-c",
                "core.hooksPath=",
                "-c",
                "core.quotepath=false",
            ]);
        Ok(cmd)
    }
    fn git(&self, args: &[&str]) -> Result<String> {
        let mut cmd = self.command()?;
        cmd.args(args);
        let out = cli::run(
            cmd,
            vec![],
            Duration::from_secs(300),
            &AtomicBool::new(false),
        )?;
        if !out.success {
            return Err(format!("Git: {}", out.stderr.trim()).into());
        }
        Ok(out.stdout)
    }
    pub fn snapshot(&self) -> Result<String> {
        if !self.repo.join("HEAD").is_file() {
            fs::create_dir_all(self.repo.parent().unwrap())?;
            self.git(&["init", "-q"])?;
        }
        self.git(&["add", "-A", "--", "."])?;
        Ok(oid(self.git(&["write-tree"])?.trim())?.to_owned())
    }
    pub fn changes(&self, before: &str, after: &str) -> Result<Revision> {
        let stats = self.git(&[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--numstat",
            "-z",
            "--no-renames",
            oid(before)?,
            oid(after)?,
            "--",
        ])?;
        let mut files = Vec::new();
        for row in stats.split_terminator('\0') {
            let mut parts = row.splitn(3, '\t');
            let add = parts.next().and_then(|s| s.parse().ok());
            let del = parts.next().and_then(|s| s.parse().ok());
            let path = parts
                .next()
                .filter(|s| safe_name(s))
                .ok_or("Caminho inválido no Git")?
                .to_owned();
            files.push(Change { path, add, del });
        }
        Ok(Revision {
            before: before.into(),
            after: after.into(),
            files,
        })
    }
    pub fn diff(&self, rev: &Revision, cursor: usize, limit: usize) -> Result<String> {
        if !(1..=100).contains(&limit) || cursor >= rev.files.len() {
            return Err("Página inválida".into());
        }
        let mut args = vec![
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            oid(&rev.before)?,
            oid(&rev.after)?,
            "--",
        ];
        for f in rev.files.iter().skip(cursor).take(limit) {
            if !safe_name(&f.path) {
                return Err("Caminho inválido".into());
            }
            args.push(&f.path);
        }
        self.git(&args)
    }
    fn checked(&self, db: &Store, id: &str, after: &str) -> Result<(Revision, bool)> {
        let events = db.run(id)?;
        let start = events
            .iter()
            .find(|e| e["type"] == "task")
            .ok_or("Execução desconhecida")?;
        let cwd = Path::new(start["cwd"].as_str().ok_or("Pasta ausente")?);
        if dunce::canonicalize(cwd)? != self.root
            || start["root"]
                .as_str()
                .is_some_and(|p| Path::new(p) != self.root)
        {
            return Err("A pasta da tarefa mudou".into());
        }
        let mut reviewed = false;
        for event in events.iter().rev() {
            if event["type"] == "undone" {
                break;
            }
            if event["type"] == "reviewed" {
                reviewed = event["after"] == after;
            }
            if event["type"] == "changes" {
                if event["after"] != after {
                    break;
                }
                let rev: Revision = serde_json::from_value(event.clone())?;
                if rev.files.is_empty() {
                    break;
                }
                return Ok((rev, reviewed));
            }
        }
        Err("Revisão desatualizada".into())
    }
    pub fn keep(&self, db: &mut Store, id: &str, after: &str) -> Result<Value> {
        let _lock = self.lock(&AtomicBool::new(false))?;
        let (_, reviewed) = self.checked(db, id, after)?;
        let event = json!({"v":1,"type":"reviewed","run":id,"after":after,"ts":now()});
        if !reviewed {
            db.append(&event)?;
        }
        Ok(event)
    }

    // Report missing blobs separately from errors. Never infer "file added" from a failed Git command.
    fn blob(&self, tree: &str, path: &str) -> Result<Option<String>> {
        let row = self.git(&["ls-tree", "-z", oid(tree)?, "--", path])?;
        if row.is_empty() {
            return Ok(None);
        }
        let (meta, name) = row
            .trim_end_matches('\0')
            .split_once('\t')
            .ok_or("Entrada inválida")?;
        let fields: Vec<_> = meta.split_whitespace().collect();
        if name != path
            || fields.len() != 3
            || !matches!(fields[0], "100644" | "100755")
            || fields[1] != "blob"
        {
            return Err("Tipo de arquivo não suportado".into());
        }
        Ok(Some(oid(fields[2])?.to_owned()))
    }
    fn path(&self, name: &str) -> Result<PathBuf> {
        if !safe_name(name) {
            return Err("Caminho inválido".into());
        }
        let mut p = self.root.clone();
        for part in Path::new(name).components() {
            p.push(part);
            match fs::symlink_metadata(&p) {
                Ok(m) if link(&m) => return Err("Link simbólico ou junção".into()),
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => break,
                Err(e) => return Err(e.into()),
            }
        }
        Ok(p)
    }
    fn undo_file(&self, rev: &Revision, name: &str) -> Result<bool> {
        let path = self.path(name)?;
        let before = self.blob(&rev.before, name)?;
        let after = self.blob(&rev.after, name)?;
        let current = match fs::symlink_metadata(&path) {
            Ok(m) if m.is_file() && !link(&m) => Some(
                self.git(&["hash-object", "--no-filters", "--", name])?
                    .trim()
                    .to_owned(),
            ),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            _ => return Ok(false),
        };
        if current != after {
            return Ok(false);
        }
        let parent = path.parent().ok_or("Pasta inválida")?;
        let prepared = if let Some(id) = before {
            let Output { status, stdout, .. } =
                self.command()?.args(["cat-file", "blob", &id]).output()?;
            if !status.success() {
                return Err("Cópia original indisponível".into());
            }
            fs::create_dir_all(parent)?;
            self.path(name)?;
            let mut file = tempfile::NamedTempFile::new_in(parent)?;
            file.write_all(&stdout)?;
            file.as_file().sync_all()?;
            Some(file)
        } else {
            None
        };
        // Rename first, verify again, then publish the original without replacing a concurrent edit.
        let mut moved = None;
        if let Some(expected) = after {
            let backup = parent.join(format!(".neural-{}", uuid::Uuid::new_v4()));
            fs::rename(&path, &backup)?;
            let valid = fs::symlink_metadata(&backup).is_ok_and(|m| m.is_file() && !link(&m))
                && self
                    .git(&[
                        "hash-object",
                        "--no-filters",
                        "--",
                        backup.to_str().unwrap_or(""),
                    ])
                    .is_ok_and(|s| s.trim() == expected);
            if !valid {
                restore_backup(&backup, &path)?;
                return Ok(false);
            }
            moved = Some(backup);
        }
        if let Some(file) = prepared
            && let Err(e) = file.persist_noclobber(&path)
        {
            if let Some(backup) = moved {
                restore_backup(&backup, &path)?;
            }
            return Err(e.error.into());
        }
        if let Some(backup) = moved {
            fs::remove_file(backup)?;
        }
        Ok(true)
    }
    pub fn undo(&self, db: &mut Store, id: &str, after: &str) -> Result<Value> {
        let _lock = self.lock(&AtomicBool::new(false))?;
        let (rev, _) = self.checked(db, id, after)?;
        if rev != self.changes(&rev.before, &rev.after)? {
            return Err("A lista de mudanças não corresponde à revisão".into());
        }
        let (mut restored, mut kept, mut errors) = (vec![], vec![], vec![]);
        for file in &rev.files {
            match self.undo_file(&rev, &file.path) {
                Ok(true) => restored.push(&file.path),
                Ok(false) => kept.push(&file.path),
                Err(e) => {
                    kept.push(&file.path);
                    errors.push(format!("{}: {e}", file.path));
                }
            }
        }
        let event = json!({"v":1,"type":"undone","ts":now(),"run":id,"restored":restored,"kept":kept,"errors":errors});
        db.append(&event)?;
        Ok(event)
    }
}
fn restore_backup(backup: &Path, path: &Path) -> Result<()> {
    if fs::hard_link(backup, path).is_err() {
        return Err(format!("Conflito. Arquivo preservado em {}", backup.display()).into());
    }
    fs::remove_file(backup)?;
    Ok(())
}
