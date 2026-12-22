use super::*;
use sha2::{Digest, Sha256};
use std::{env, path::PathBuf};

// Match Python json.dumps(sort_keys=True), including spaces and surrogate pairs.
fn canonical(v: &Value) -> String {
    match v {
        Value::Object(m) => {
            let mut fields = m.iter().collect::<Vec<_>>();
            fields.sort_by_key(|(k, _)| *k);
            format!(
                "{{{}}}",
                fields
                    .into_iter()
                    .map(|(k, v)| format!("{}: {}", canonical(&json!(k)), canonical(v)))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
        Value::Array(a) => format!(
            "[{}]",
            a.iter().map(canonical).collect::<Vec<_>>().join(", ")
        ),
        _ => v
            .to_string()
            .encode_utf16()
            .map(|c| {
                if c >= 127 {
                    format!("\\u{c:04x}")
                } else {
                    (c as u8 as char).to_string()
                }
            })
            .collect(),
    }
}
fn digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text))
}
fn config(path: &Path) -> Result<Value> {
    if !path.try_exists()? {
        return Ok(json!({}));
    }
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.len() > 8_000_000 {
        return Err("Manifesto indisponível".into());
    }
    if meta.len() == 0 {
        return Ok(json!({}));
    }
    let text = fs::read_to_string(path)?;
    let text = text.trim_start_matches('\u{feff}');
    if path.extension().is_some_and(|x| x == "toml") {
        Ok(serde_json::to_value(toml::from_str::<toml::Value>(text)?)?)
    } else {
        Ok(serde_json::from_str(text)?)
    }
}
fn spec(meta: &Entry, raw: &Value) -> Option<Spec> {
    if meta.origin.ends_with("plugin")
        || raw["disabled"] == true
        || raw["enabled"] == false
        || raw["type"] == "sse"
    {
        return None;
    }
    for k in [
        "headers",
        "http_headers",
        "env_http_headers",
        "bearer_token_env_var",
        "oauth",
        "cwd",
        "disabled_tools",
        "enabled_tools",
        "disabledTools",
        "enabledTools",
    ] {
        if !matches!(&raw[k], Value::Null | Value::Bool(false))
            && raw[k] != json!({})
            && raw[k] != json!([])
            && raw[k] != ""
        {
            return None;
        }
    }
    let mut entry = Entry {
        name: meta.name.clone(),
        ..Default::default()
    };
    for key in ["url", "serverUrl", "httpUrl"] {
        if !raw[key].is_null() {
            entry.url = raw[key].as_str()?.into();
            break;
        }
    }
    if entry.url.is_empty() {
        entry.command = raw["command"].as_str()?.into();
        if let Some(args) = raw.get("args") {
            entry.args = serde_json::from_value(args.clone()).ok()?;
        }
    }
    let env: BTreeMap<String, String> = match raw.get("env") {
        Some(e) => serde_json::from_value(e.clone()).ok()?,
        None => BTreeMap::new(),
    };
    if env.keys().any(|k| k.is_empty() || k.contains(['=', '\0']))
        || env
            .values()
            .chain(&entry.args)
            .chain([&entry.command, &entry.url])
            .any(|x| x.contains(concat!("$", "{")) || x.contains('\0'))
    {
        return None;
    }
    entry.validate().ok()?;
    Some(Spec { entry, env })
}
fn children(dir: PathBuf) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
}
#[derive(Default)]
pub struct Catalog {
    /// In the order of the files, as the page lists them.
    pub entries: indexmap::IndexMap<String, Entry>,
    pub errors: Vec<String>,
    specs: BTreeMap<String, Spec>,
}
impl Catalog {
    pub fn supported(&self, row: &Entry) -> bool {
        self.specs.contains_key(&row.source)
    }
    pub(super) fn resolve(&self, row: &Entry) -> Result<Spec> {
        let s = self
            .specs
            .get(&row.source)
            .filter(|s| {
                s.entry.name == row.name && self.entries[&row.source].fingerprint == row.fingerprint
            })
            .ok_or("Origem alterada ou indisponível. Revise o vínculo.")?;
        let mut entry = s.entry.clone();
        entry.providers = row.providers.clone();
        entry.tools = row.tools.clone();
        Ok(Spec {
            entry,
            env: s.env.clone(),
        })
    }
    pub fn discover(project: &Path) -> Self {
        let home = env::var_os("USERPROFILE")
            .or_else(|| env::var_os("HOME"))
            .map(PathBuf::from)
            .unwrap_or_default();
        let override_dir = |key: &str| {
            env::var_os(key)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        Self::scan(
            project,
            &home,
            override_dir("CLAUDE_CONFIG_DIR"),
            override_dir("CODEX_HOME"),
        )
    }
    pub fn scan(root: &Path, home: &Path, custom: Option<PathBuf>, codex: Option<PathBuf>) -> Self {
        let mut out = Self::default();
        let claude = custom.clone().unwrap_or_else(|| home.join(".claude"));
        let codex = codex.unwrap_or_else(|| home.join(".codex"));
        let mut files = vec![
            (
                "Claude",
                custom.as_deref().unwrap_or(home).join(".claude.json"),
            ),
            ("Claude", claude.join("settings.json")),
            ("Claude", root.join(".mcp.json")),
            ("Claude", root.join(".claude/settings.local.json")),
            ("Codex", codex.join("config.toml")),
            ("Codex", root.join(".codex/config.toml")),
            ("Agy", home.join(".gemini/config/mcp_config.json")),
            ("Agy", home.join(".gemini/antigravity/mcp_config.json")),
            ("Agy", root.join(".agents/mcp_config.json")),
        ];
        for plugin in children(codex.join("plugins/cache")).flat_map(children) {
            if let Some(path) = children(plugin)
                .map(|v| v.join(".mcp.json"))
                .filter(|p| p.is_file())
                .max_by_key(|p| p.metadata().and_then(|m| m.modified()).ok())
            {
                files.push(("Codex · plugin", path));
            }
        }
        for plugin in children(home.join(".gemini/config/plugins")) {
            files.push(("Agy · plugin", plugin.join("mcp_config.json")));
        }
        let same = |path: &str| key(Path::new(path)).is_ok_and(|p| key(root).is_ok_and(|r| r == p));
        match config(&claude.join("plugins/installed_plugins.json")) {
            Ok(data) => {
                for items in data["plugins"]
                    .as_object()
                    .into_iter()
                    .flat_map(|m| m.values())
                {
                    for install in items.as_array().into_iter().flatten() {
                        if let Some(path) = install["installPath"].as_str()
                            && install["projectPath"].as_str().is_none_or(same)
                        {
                            files.push(("Claude · plugin", Path::new(path).join(".mcp.json")));
                        }
                    }
                }
            }
            Err(_) => out.errors.push("Plugins do Claude".into()),
        }
        for (origin, path) in files {
            let Ok(data) = config(&path) else {
                out.errors.push(format!(
                    "{origin} · {}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                ));
                continue;
            };
            let mut entries = data
                .get("mcpServers")
                .or_else(|| data.get("mcp_servers"))
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            if path.ends_with(".claude.json") {
                for (folder, settings) in data["projects"].as_object().into_iter().flatten() {
                    if same(folder)
                        && let Some(m) = settings["mcpServers"].as_object()
                    {
                        entries.extend(m.clone());
                    }
                }
            }
            for (label, raw) in entries {
                if raw.as_object().is_none_or(|m| m.is_empty())
                    || label.starts_with("neural_")
                        && raw["args"]
                            .as_array()
                            .is_some_and(|a| a.iter().any(|v| v == "--relay"))
                {
                    continue;
                }
                let path = path.components().collect::<PathBuf>();
                let uid = digest(&format!("{origin}/{}/{label}", path.display()))[..16].to_string();
                let meta = Entry {
                    name: format!("mcp_{uid}"),
                    label,
                    source: uid.clone(),
                    origin: origin.into(),
                    fingerprint: digest(&canonical(&raw)),
                    transport: if ["url", "serverUrl", "httpUrl"]
                        .iter()
                        .any(|k| raw[*k].is_string())
                    {
                        "HTTP"
                    } else {
                        "stdio"
                    }
                    .into(),
                    ..Default::default()
                };
                if let Some(s) = spec(&meta, &raw) {
                    out.specs.insert(uid.clone(), s);
                }
                out.entries.insert(uid, meta);
            }
        }
        out
    }
}
