use super::*;
use std::{path::PathBuf, sync::LazyLock};
struct Active {
    project: String,
    provider: String,
    names: Vec<String>,
}
static ACTIVE: LazyLock<Mutex<BTreeMap<PathBuf, Active>>> = LazyLock::new(Default::default);
pub fn activity(project: &Path, name: &str) -> Vec<(String, bool)> {
    let Ok(k) = key(project) else { return vec![] };
    ACTIVE
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, s)| s.project == k && s.names.iter().any(|n| n == name))
        .map(|(folder, s)| {
            (
                s.provider.clone(),
                folder.join(format!("{name}.ready")).is_file(),
            )
        })
        .collect()
}
struct Workspace {
    path: PathBuf,
    previous: Option<Vec<u8>>,
    updated: Vec<u8>,
    created: bool,
}
fn safe(path: &Path) -> bool {
    if let Ok(meta) = path.symlink_metadata() {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return false;
            }
        }
        if meta.is_symlink() {
            return false;
        }
    }
    true
}
impl Workspace {
    fn install(root: &Path, servers: &serde_json::Map<String, Value>) -> Result<Self> {
        let _guard = LOCK.lock().unwrap();
        let dir = root.join(".agents");
        let path = dir.join("mcp_config.json");
        if !safe(&dir) || !safe(&path) {
            return Err("Caminho MCP inseguro".into());
        }
        let created = !dir.try_exists()?;
        let previous = if path.try_exists()? {
            Some(fs::read(&path)?)
        } else {
            None
        };
        let mut obj = match &previous {
            Some(bytes) => serde_json::from_slice(bytes)?,
            None => json!({}),
        };
        let entries = obj
            .as_object_mut()
            .ok_or("Configuração Agy inválida")?
            .entry("mcpServers")
            .or_insert(json!({}))
            .as_object_mut()
            .ok_or("Servidores Agy inválidos")?;
        if servers.keys().any(|k| entries.contains_key(k)) {
            return Err("Nome MCP já em uso no Agy".into());
        }
        entries.extend(servers.clone());
        let updated = serde_json::to_vec_pretty(&obj)?;
        if created {
            fs::create_dir(&dir)?;
        }
        replace(&path, &updated)?;
        Ok(Self {
            path,
            previous,
            updated,
            created,
        })
    }
}
impl Drop for Workspace {
    fn drop(&mut self) {
        let _guard = LOCK.lock().unwrap();
        let dir = self.path.parent().unwrap();
        if !safe(dir)
            || !safe(&self.path)
            || fs::read(&self.path).ok().as_ref() != Some(&self.updated)
        {
            return;
        }
        if let Some(old) = &self.previous {
            let _ = replace(&self.path, old);
        } else {
            let _ = fs::remove_file(&self.path);
        }
        if self.created {
            let _ = fs::remove_dir(dir);
        }
    }
}
#[derive(Default)]
pub struct Session {
    pub args: Vec<String>,
    workspace: Option<Workspace>,
    folder: Option<tempfile::TempDir>,
}
impl Drop for Session {
    fn drop(&mut self) {
        if let Some(dir) = &self.folder {
            ACTIVE.lock().unwrap().remove(dir.path());
        }
    }
}
impl Session {
    pub fn start(
        home: &Path,
        project: &Path,
        cwd: &Path,
        provider: &str,
        mode: &str,
    ) -> Result<Self> {
        let mut session = Self::default();
        if mode == "plan" || !cli::PROVIDERS.iter().any(|p| p.0 == provider) {
            return Ok(session);
        }
        let entries: Vec<_> = list(home, project)?
            .into_iter()
            .filter(|e| e.providers.iter().any(|p| p == provider))
            .collect();
        if entries.is_empty() {
            return Ok(session);
        }
        let project_key = key(project)?;
        let catalog = if entries.iter().any(|e| !e.source.is_empty()) {
            Catalog::discover(project)
        } else {
            Catalog::default()
        };
        let folder = tempfile::Builder::new().prefix("neural-mcp-").tempdir()?;
        let mut servers = serde_json::Map::new();
        let mut rules = vec![];
        let mut names = vec![];
        for row in entries {
            let spec = match row.resolve(&catalog) {
                Ok(spec) => spec,
                Err(_) if !row.source.is_empty() => continue,
                Err(e) => return Err(e),
            };
            let name = format!("neural_{}", row.name);
            let entry = spec.entry;
            let server = if !entry.url.is_empty() {
                match provider {
                    "gemini" => json!({"serverUrl":entry.url}),
                    "claude" => json!({"url":entry.url,"type":"http"}),
                    _ => json!({"url":entry.url}),
                }
            } else {
                let config = folder.path().join(format!("{}.json", row.name));
                let data = json!({"command":entry.command,"args":entry.args,"env":spec.env});
                replace(&config, &serde_json::to_vec(&data)?)?;
                json!({"command":helper()?,"args":["--relay",config]})
            };
            for tool in &row.tools {
                match provider {
                    "gemini" => rules.push(format!("mcp({name}/{tool})")),
                    "claude" => rules.push(format!("mcp__{name}__{tool}")),
                    _ => session.args.extend([
                        "-c".into(),
                        format!("mcp_servers.{name}.tools.{tool}.approval_mode=\"approve\""),
                    ]),
                }
            }
            if provider == "chatgpt" {
                for (field, value) in server.as_object().unwrap() {
                    session
                        .args
                        .extend(["-c".into(), format!("mcp_servers.{name}.{field}={value}")]);
                }
            }
            names.push(row.name);
            servers.insert(name, server);
        }
        if names.is_empty() {
            return Ok(session);
        }
        if provider == "gemini" {
            session.workspace = Some(Workspace::install(cwd, &servers)?);
            if !rules.is_empty() {
                session.args.extend([
                    "--settings".into(),
                    json!({"permissions":{"allow":rules}}).to_string(),
                ]);
            }
        } else if provider == "claude" {
            session.args.extend([
                "--mcp-config".into(),
                json!({"mcpServers":servers}).to_string(),
            ]);
            if !rules.is_empty() {
                session
                    .args
                    .extend(["--allowedTools".into(), rules.join(",")]);
            }
        }
        ACTIVE.lock().unwrap().insert(
            folder.path().to_owned(),
            Active {
                project: project_key,
                provider: provider.into(),
                names,
            },
        );
        session.folder = Some(folder);
        Ok(session)
    }
}
