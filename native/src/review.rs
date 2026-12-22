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
    index: Option<PathBuf>,
}
/// A three-way merge that has not touched the project yet.
pub struct Merge {
    pub revision: Revision,
    pub conflicts: Vec<String>,
}
/// The private checkout used by one part of a plan. Dropping it removes the folder.
pub struct Checkout {
    pub shadow: Shadow,
    pub base: String,
}
impl Drop for Checkout {
    fn drop(&mut self) {
        // Remove links first, so deleting the copy never reaches the original folders.
        for entry in fs::read_dir(&self.shadow.root)
            .into_iter()
            .flatten()
            .flatten()
        {
            if entry.metadata().is_ok_and(|m| link(&m)) {
                let _ = fs::remove_dir(entry.path()).or_else(|_| fs::remove_file(entry.path()));
            }
        }
        let _ = fs::remove_dir_all(&self.shadow.root);
        if let Some(index) = &self.shadow.index {
            let _ = fs::remove_file(index);
        }
    }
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
pub(crate) fn link(meta: &fs::Metadata) -> bool {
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
            index: None,
        })
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn checkout(&self) -> Result<Checkout> {
        let base = self.snapshot()?;
        let work = self.profile.join("work");
        let name = uuid::Uuid::new_v4().simple().to_string();
        let copy = Checkout {
            base,
            shadow: Self {
                root: work.join(&name),
                repo: self.repo.clone(),
                profile: self.profile.clone(),
                index: Some(work.join(format!("{name}.index"))),
            },
        };
        let root = &copy.shadow.root;
        fs::create_dir_all(root)?;
        copy.shadow.git(&["read-tree", &copy.base])?;
        copy.shadow.git(&["checkout-index", "-a", "-f"])?;
        // shortcut: only the first level; ignored folders deeper in the tree (a/node_modules) stay out.
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            let target = root.join(entry.file_name());
            if entry.file_name().eq_ignore_ascii_case(".git") || target.exists() {
                continue;
            }
            let name = entry.file_name();
            let name = name.to_str().ok_or("Nome de arquivo inválido")?;
            if !entry.path().is_dir() {
                fs::copy(entry.path(), target)?;
            } else if self.git(&["check-ignore", "-q", "--", name]).is_ok() {
                #[cfg(windows)]
                junction::create(entry.path(), target)?;
                #[cfg(not(windows))]
                std::os::unix::fs::symlink(entry.path(), target)?;
            } else {
                fs::create_dir(target)?;
            }
        }
        Ok(copy)
    }
    pub fn merge(&self, base: &str, mine: &str) -> Result<Merge> {
        let before = self.snapshot()?;
        let mut cmd = self.command()?;
        cmd.args([
            "merge-tree",
            "--write-tree",
            "--name-only",
            "--no-messages",
            "-z",
            &format!("--merge-base={}", oid(base)?),
            &before,
            oid(mine)?,
        ]);
        let out = cli::run(
            cmd,
            vec![],
            Duration::from_secs(300),
            &AtomicBool::new(false),
        )?;
        // Exit code 1 means a tree with conflict markers.
        if !matches!(out.code, Some(0 | 1)) {
            return Err(format!("Git: {}", out.stderr.trim()).into());
        }
        let mut rows = out.stdout.split_terminator('\0');
        let after = oid(rows.next().unwrap_or(""))?.to_owned();
        let mut conflicts: Vec<_> = rows.map(String::from).collect();
        conflicts.sort();
        conflicts.dedup();
        Ok(Merge {
            revision: self.changes(&before, &after)?,
            conflicts,
        })
    }
    pub fn apply(&self, merge: &Merge) -> Result<()> {
        let rev = &merge.revision;
        for file in &rev.files {
            self.path(&file.path)?;
        }
        let tree = self.git(&["ls-tree", "-r", "-z", "--name-only", oid(&rev.after)?])?;
        let tree: std::collections::HashSet<_> = tree.split_terminator('\0').collect();
        self.git(&["read-tree", &rev.after])?;
        let (keep, gone): (Vec<_>, Vec<_>) = rev
            .files
            .iter()
            .map(|f| f.path.as_str())
            .partition(|p| tree.contains(p));
        for name in gone {
            match fs::remove_file(self.path(name)?) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        if !keep.is_empty() {
            let list = keep.iter().flat_map(|p| [p.as_bytes(), b"\0"]).flatten();
            self.feed(
                &["checkout-index", "-f", "-z", "--stdin"],
                list.copied().collect(),
            )?;
        }
        Ok(())
    }
    /// None while another run, or another Neural process, uses the folder.
    pub fn try_lock(&self) -> Result<Option<File>> {
        let locks = self.profile.join("locks");
        fs::create_dir_all(&locks)?;
        let f = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(locks.join(self.repo.file_name().unwrap()))?;
        match f.try_lock() {
            Ok(()) => Ok(Some(f)),
            Err(fs::TryLockError::WouldBlock) => Ok(None),
            Err(fs::TryLockError::Error(e)) => Err(e.into()),
        }
    }
    pub fn lock(&self, cancel: &AtomicBool) -> Result<File> {
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(io::Error::from(io::ErrorKind::Interrupted).into());
            }
            if let Some(file) = self.try_lock()? {
                return Ok(file);
            }
            std::thread::sleep(Duration::from_millis(50));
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
            .envs(self.index.iter().map(|i| ("GIT_INDEX_FILE", i)))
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
                "-c",
                "core.longpaths=true",
            ]);
        Ok(cmd)
    }
    fn git(&self, args: &[&str]) -> Result<String> {
        self.feed(args, vec![])
    }
    fn feed(&self, args: &[&str], input: Vec<u8>) -> Result<String> {
        let mut cmd = self.command()?;
        cmd.args(args);
        let out = cli::run(
            cmd,
            input,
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
