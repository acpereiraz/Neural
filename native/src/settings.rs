//! User configuration, routing memory and team skills kept in the profile.
use crate::{cli, engine::Result};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

pub const PERMISSIONS: [&str; 4] = ["plan", "edits", "auto", "bypass"];
static LOCK: Mutex<()> = Mutex::new(());

pub fn home() -> PathBuf {
    std::env::var_os("APPDATA")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Neural Rust Preview")
}
pub fn write(path: &Path, data: &[u8]) -> Result<()> {
    let dir = path.parent().ok_or("Pasta inválida")?;
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(data)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}
fn local(home: &Path) -> Result<Map<String, Value>> {
    match fs::read(home.join("config.local.json")) {
        Ok(data) => Ok(serde_json::from_slice(&data)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Map::new()),
        Err(e) => Err(e.into()),
    }
}
/// Top-level local keys replace the bundled ones, like V2.
pub fn load(home: &Path) -> Result<Value> {
    let mut cfg = cli::defaults();
    cfg.as_object_mut().unwrap().extend(local(home)?);
    check(&cfg)?;
    Ok(cfg)
}
pub fn save(home: &Path, changes: &Value) -> Result<Value> {
    let _guard = LOCK.lock().unwrap();
    let base = cli::defaults();
    let changes = changes.as_object().ok_or("Configuração inválida")?;
    for (key, value) in changes {
        if base.get(key).map(std::mem::discriminant) != Some(std::mem::discriminant(value)) {
            return Err(format!("Configuração inválida: {key}").into());
        }
    }
    let mut own = local(home)?;
    own.extend(changes.clone());
    let mut cfg = base;
    cfg.as_object_mut().unwrap().extend(own.clone());
    check(&cfg)?;
    write(
        &home.join("config.local.json"),
        &serde_json::to_vec_pretty(&own)?,
    )?;
    Ok(cfg)
}
fn args(v: &Value) -> bool {
    v.is_null() || v.as_array().is_some_and(|a| a.iter().all(Value::is_string))
}
/// A broken structure would stop every later run, so refuse it before saving.
pub fn check(cfg: &Value) -> Result<()> {
    let warriors = cfg["warriors"].as_object().filter(|w| {
        w.values()
            .all(|w| args(&w["cmd"]) && w["cmd"].as_array().is_some_and(|c| !c.is_empty()))
    });
    let known = |v: &Value| {
        v.as_str()
            .is_some_and(|n| warriors.is_some_and(|w| w.contains_key(n)))
    };
    let tiers = cfg["tiers"].as_array().is_some_and(|t| {
        t.len() == 3
            && t.iter().all(|t| {
                known(&t["warrior"])
                    && t["agents"].as_array().is_some_and(|a| {
                        a.len() == 3
                            && a.iter().all(|a| {
                                a["name"].as_str().is_some_and(|n| !n.is_empty())
                                    && args(&a["args"])
                            })
                    })
            })
    });
    let orch = &cfg["orchestrator"];
    if !tiers || !known(&orch["warrior"]) || !args(&orch["args"]) {
        return Err(
            "Estrutura inválida em warriors, tiers ou orchestrator (3 níveis de 3 agentes)".into(),
        );
    }
    if !cfg["permission"]
        .as_str()
        .is_some_and(|p| PERMISSIONS.contains(&p))
    {
        return Err("Permissão desconhecida".into());
    }
    if cfg["prompt_max_chars"].as_u64().is_none() {
        return Err("prompt_max_chars precisa ser positivo ou zero".into());
    }
    for key in [
        "max_parallel",
        "timeout_seconds",
        "classify_timeout_seconds",
        "plan_max_subtasks",
    ] {
        if cfg[key].as_u64().is_none_or(|n| n < 1) {
            return Err(format!("{key} precisa ser pelo menos 1").into());
        }
    }
    let level = |v: &Value| v == "auto" || v.as_u64().is_some_and(|n| (1..=9).contains(&n));
    let strategies = cfg["strategies"].as_object().ok_or("Modelos inválidos")?;
    for (name, model) in strategies {
        let valid = model["steps"].as_array().is_some_and(|steps| {
            !steps.is_empty()
                && steps.iter().all(|s| {
                    s.is_object()
                        && (s["level"].is_null() || level(&s["level"]))
                        && (s["role"].is_null() || s["role"].is_string())
                        && (s["levels"].is_null()
                            || s["levels"]
                                .as_array()
                                .is_some_and(|l| !l.is_empty() && l.iter().all(level)))
                })
        });
        if !valid {
            return Err(format!("Modelo de orquestração inválido: {name}").into());
        }
    }
    if !cfg["strategy"]
        .as_str()
        .is_some_and(|s| strategies.contains_key(s))
    {
        return Err("Modelo de orquestração não existe".into());
    }
    Ok(())
}

/// A damaged cache only costs one classification, so it reads as empty.
pub fn state(home: &Path) -> Value {
    fs::read(home.join("state.json"))
        .ok()
        .and_then(|d| serde_json::from_slice(&d).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}
pub fn update_state(home: &Path, change: impl FnOnce(&mut Value)) -> Result<()> {
    let _guard = LOCK.lock().unwrap();
    let mut data = state(home);
    change(&mut data);
    write(&home.join("state.json"), &serde_json::to_vec(&data)?)
}
fn task_key(task: &str) -> String {
    let text = task
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    format!("{:x}", Sha256::digest(text))[..16].into()
}
pub fn known_level(home: &Path, task: &str) -> Option<u8> {
    state(home)["classify_cache"][task_key(task)]
        .as_u64()
        .filter(|n| (1..=9).contains(n))
        .map(|n| n as u8)
}
pub fn remember_level(home: &Path, task: &str, level: u8) -> Result<()> {
    update_state(home, |s| {
        if !s["classify_cache"].is_object() {
            s["classify_cache"] = json!({});
        }
        let cache = s["classify_cache"].as_object_mut().unwrap();
        // shortcut: the map is sorted by hash, so this evicts an arbitrary entry; order by age if hits matter.
        if cache.len() >= 500
            && let Some(old) = cache.keys().next().cloned()
        {
            cache.remove(&old);
        }
        cache.insert(task_key(task), json!(level));
    })
}

const CORE: &str = include_str!("../../skills/neural-core/SKILL.md");
fn body(text: &str) -> String {
    let text = text.replace("\r\n", "\n");
    text.strip_prefix("---\n")
        .and_then(|t| t.split_once("\n---\n"))
        .map_or(text.as_str(), |t| t.1)
        .trim()
        .into()
}
fn skill_file(home: &Path, name: &str) -> PathBuf {
    home.join("skills").join(name).join("SKILL.md")
}
fn valid_name(name: &str) -> bool {
    (1..=41).contains(&name.len())
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}
pub fn skills(home: &Path) -> Vec<(String, String)> {
    let mut list = vec![("neural-core".to_owned(), body(CORE))];
    for dir in fs::read_dir(home.join("skills"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = dir.file_name().to_string_lossy().into_owned();
        if valid_name(&name)
            && name != "neural-core"
            && let Ok(text) = fs::read_to_string(skill_file(home, &name))
        {
            list.push((name, body(&text)));
        }
    }
    list.sort();
    list
}
pub fn rules(home: &Path, cfg: &Value) -> String {
    let all = skills(home);
    let text: Vec<_> = cfg["skills"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| all.iter().find(|s| *n == s.0).map(|s| s.1.as_str()))
        .collect();
    if text.is_empty() {
        String::new()
    } else {
        format!("REGRAS DA EQUIPE:\n{}\n\n", text.join("\n\n"))
    }
}
pub fn hub() -> Value {
    serde_json::from_str(include_str!("../../skills/hub.json")).expect("bundled skills")
}
fn github(url: &str) -> Result<String> {
    const RAW: &str = "https://raw.githubusercontent.com/";
    let url = match url.strip_prefix("https://github.com/") {
        Some(path) => format!("{RAW}{}", path.replacen("/blob/", "/", 1)),
        None => url.into(),
    };
    if !url.starts_with(RAW) {
        return Err("Use um endereço do GitHub (github.com ou raw.githubusercontent.com)".into());
    }
    Ok(url)
}
/// Installed skills stay off until the user enables them.
pub fn install_skill(home: &Path, name: &str, url: &str) -> Result<()> {
    if !valid_name(name) {
        return Err("Nome inválido (use a-z, 0-9 e -)".into());
    }
    let file = skill_file(home, name);
    if file.exists() || name == "neural-core" {
        return Err(format!("A skill {name} já existe").into());
    }
    let reply = ureq::get(&github(url)?)
        .timeout(std::time::Duration::from_secs(20))
        .call()
        .map_err(|e| format!("Não foi possível baixar: {e}"))?;
    if !reply
        .get_url()
        .starts_with("https://raw.githubusercontent.com/")
    {
        return Err("O link redirecionou para fora do GitHub".into());
    }
    let mut data = Vec::new();
    reply.into_reader().take(200_001).read_to_end(&mut data)?;
    if data.len() > 200_000 {
        return Err("Arquivo grande demais para uma skill".into());
    }
    let text = String::from_utf8(data).map_err(|_| "O arquivo não é texto UTF-8")?;
    write(&file, text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_settings_are_validated_before_saving() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let cfg = save(home, &json!({"max_parallel":2,"verify_cmd":"cargo test"})).unwrap();
        assert_eq!(cfg["max_parallel"], 2);
        for bad in [
            json!({"unknown":1}),
            json!({"max_parallel":0}),
            json!({"max_parallel":"2"}),
            json!({"permission":"root"}),
            json!({"strategy":"missing"}),
            json!({"strategies":{"hierarquia":{"steps":[{"level":10}]}}}),
            json!({"tiers":[]}),
            json!({"orchestrator":{"warrior":"other"}}),
        ] {
            assert!(save(home, &bad).is_err(), "{bad}");
        }
        assert_eq!(load(home).unwrap(), cfg);
    }
    #[test]
    fn levels_and_skills() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        remember_level(home, "Corrija  o Login", 6).unwrap();
        assert_eq!(known_level(home, "corrija o login"), Some(6));
        assert_eq!(known_level(home, "outra"), None);
        write(
            &skill_file(home, "extra"),
            b"---\r\nname: extra\r\n---\r\nSeja breve.",
        )
        .unwrap();
        let mut cfg = cli::defaults();
        assert!(!rules(home, &cfg).contains("Seja breve"));
        cfg["skills"] = json!(["extra"]);
        assert_eq!(rules(home, &cfg), "REGRAS DA EQUIPE:\nSeja breve.\n\n");
        assert!(install_skill(home, "../x", "https://github.com/a/b/blob/main/x").is_err());
        assert!(github("https://example.com/SKILL.md").is_err());
        assert_eq!(
            github("https://github.com/a/b/blob/main/S.md").unwrap(),
            "https://raw.githubusercontent.com/a/b/main/S.md"
        );
    }
}
