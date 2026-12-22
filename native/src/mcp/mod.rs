//! Project grants use the same file and reference fingerprints as Neural V2.
mod discovery;
mod session;
mod transport;
use crate::{cli, engine::Result};
pub use discovery::Catalog;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
pub use session::{Session, activity};
use std::{collections::BTreeMap, fs, io::Write, path::Path, sync::Mutex};
pub use transport::{demo, probe, relay};

static LOCK: Mutex<()> = Mutex::new(());
pub fn key(path: &Path) -> Result<String> {
    let path = dunce::canonicalize(path)?;
    let s = path.to_str().ok_or("Caminho inválido")?;
    Ok(if cfg!(windows) {
        s.to_lowercase()
    } else {
        s.to_string()
    })
}
fn replace(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().ok_or("Pasta inválida")?)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}
#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Entry {
    pub name: String,
    pub providers: Vec<String>,
    pub tools: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub fingerprint: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub origin: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub transport: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub command: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub url: String,
}
pub struct Spec {
    pub(crate) entry: Entry,
    pub(crate) env: BTreeMap<String, String>,
}
impl Entry {
    pub fn title(&self) -> String {
        if self.source.is_empty() {
            self.name.clone()
        } else {
            format!("{} · {}", self.label, self.origin)
        }
    }
    fn validate(&self) -> Result<()> {
        let identifier = |s: &str, n| {
            !s.is_empty()
                && s.len() <= n
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
        };
        if !identifier(&self.name, 40) || !self.name.as_bytes()[0].is_ascii_alphabetic() {
            return Err(
                "Nome inválido. Comece com uma letra e use até 40 letras, números, _ ou -.".into(),
            );
        }
        if self.tools.len() > 100
            || self.tools.iter().any(|t| !identifier(t, 100))
            || self
                .providers
                .iter()
                .any(|p| !cli::PROVIDERS.iter().any(|(k, _)| k == p))
        {
            return Err("Lista de ferramentas ou provedores inválida".into());
        }
        if !self.source.is_empty() {
            return Ok(());
        }
        if !self.url.is_empty() {
            let u = url::Url::parse(&self.url)?;
            if !u.has_host()
                || !u.username().is_empty()
                || u.password().is_some()
                || u.query().is_some()
                || u.fragment().is_some()
                || !(u.scheme() == "https"
                    || u.scheme() == "http"
                        && matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")))
            {
                return Err(
                    "Use HTTPS ou HTTP local sem credenciais, consulta ou fragmento".into(),
                );
            }
        } else if self.command.trim().is_empty()
            || self.command.contains('\0')
            || self.args.iter().any(|v| v.contains('\0'))
        {
            return Err("Executável ou argumentos inválidos".into());
        }
        Ok(())
    }
    pub fn demo() -> Result<Self> {
        Ok(Self {
            name: "neural_demo".into(),
            command: helper()?.to_string_lossy().into_owned(),
            args: vec!["--demo".into()],
            tools: vec!["neural_ping".into()],
            ..Self::default()
        })
    }
    pub fn resolve(&self, catalog: &Catalog) -> Result<Spec> {
        self.validate()?;
        if !self.source.is_empty() {
            return catalog.resolve(self);
        }
        let mut entry = self.clone();
        if self.name == "neural_demo"
            && (self.args == ["--demo"]
                || self.args.len() == 3
                    && self.args[0] == "-I"
                    && self.args[1].ends_with("neural_mcp.py")
                    && self.args[2] == "--demo")
        {
            entry.command = Self::demo()?.command;
            entry.args = vec!["--demo".into()];
        }
        Ok(Spec {
            entry,
            env: BTreeMap::new(),
        })
    }
}
fn helper() -> Result<std::path::PathBuf> {
    let exe = std::env::current_exe()?;
    let base = exe.parent().ok_or("Pasta indisponível")?;
    let dir = if cfg!(debug_assertions) && (base.ends_with("deps") || base.ends_with("out")) {
        base.ancestors()
            .find(|p| p.ends_with("debug"))
            .unwrap_or(base)
    } else {
        base
    };
    Ok(dir.join(format!("neural-probe{}", std::env::consts::EXE_SUFFIX)))
}
fn read(home: &Path) -> Result<Value> {
    let file = home.join("mcp-projects.json");
    if !file.try_exists()? {
        return Ok(json!({}));
    }
    let obj: Value = serde_json::from_slice(&fs::read(file)?)?;
    if !obj.is_object() {
        return Err("Cadastro MCP inválido".into());
    }
    Ok(obj)
}
pub fn list(home: &Path, project: &Path) -> Result<Vec<Entry>> {
    let _guard = LOCK.lock().unwrap();
    let obj = read(home)?;
    let Some(rows) = obj.get(key(project)?) else {
        return Ok(vec![]);
    };
    let mut out = vec![];
    for (name, v) in rows.as_object().ok_or("Projeto MCP inválido")? {
        let row: Entry = serde_json::from_value(v.clone())?;
        if row.name != *name {
            return Err("Nome MCP divergente".into());
        }
        out.push(row);
    }
    Ok(out)
}
pub fn update(home: &Path, project: &Path, row: &Entry, delete: bool) -> Result<()> {
    let _guard = LOCK.lock().unwrap();
    let mut obj = read(home)?;
    let project_key = key(project)?;
    if obj.get(&project_key).is_none() {
        obj[&project_key] = json!({});
    }
    let rows = obj[&project_key]
        .as_object_mut()
        .ok_or("Projeto MCP inválido")?;
    if delete {
        rows.remove(&row.name);
    } else {
        row.validate()?;
        let mut clean = row.clone();
        if !row.source.is_empty() {
            let catalog = Catalog::discover(project);
            row.resolve(&catalog)?;
            clean = catalog.entries[&row.source].clone();
            clean.providers = row.providers.clone();
            clean.tools = row.tools.clone();
        } else if !row.url.is_empty() {
            clean.command.clear();
            clean.args.clear();
        }
        let mut v = serde_json::to_value(&clean)?;
        if !clean.command.is_empty() {
            v["args"] = json!(clean.args);
        }
        rows.insert(row.name.clone(), v);
    }
    fs::create_dir_all(home)?;
    replace(
        &home.join("mcp-projects.json"),
        &serde_json::to_vec_pretty(&obj)?,
    )
}
