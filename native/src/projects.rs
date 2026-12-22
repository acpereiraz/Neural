//! V2 stores its project list as a JSON string and its resolved roots separately.
use crate::engine::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

const KEYS: [&str; 3] = ["neural.projects", "neural.cwd", "neural.welcomed"];

#[derive(Serialize, Deserialize, Clone, Debug)]
struct Entry {
    path: PathBuf,
    #[serde(flatten)]
    metadata: serde_json::Map<String, Value>,
}
#[derive(Clone, Default, Debug)]
pub struct Projects {
    entries: Vec<Entry>,
    roots: Vec<(PathBuf, Option<PathBuf>)>,
    current: Option<PathBuf>,
}
impl Projects {
    pub fn load(profile: &Path) -> Result<Self> {
        let bytes = match fs::read(profile.join("projects.json")) {
            Ok(data) => data,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.into()),
        };
        let prefs: Value = serde_json::from_slice(&bytes)?;
        if !prefs.is_object() {
            return Err("Preferências inválidas".into());
        }
        let entries: Vec<Entry> =
            serde_json::from_str(prefs["neural.projects"].as_str().unwrap_or("[]"))?;
        let roots = if prefs["roots"].is_null() {
            vec![]
        } else {
            serde_json::from_value(prefs["roots"].clone())?
        };
        let current = prefs["neural.cwd"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        Ok(Self {
            entries,
            roots,
            current,
        })
    }
    /// Add projects from another profile. Folders that moved must be picked again.
    pub fn merge(from: &Path, home: &Path) -> Result<()> {
        let (old, mut own) = (Self::load(from)?, Self::load(home)?);
        for entry in old.entries {
            if own.entries.iter().any(|e| e.path == entry.path) {
                continue;
            }
            if let Some(root) = old.roots.iter().find(|r| r.0 == entry.path) {
                own.roots.push(root.clone());
            }
            own.entries.push(entry);
        }
        own.save(home)
    }
    /// The page's own keys, as the V2 bridge returned them.
    pub fn preferences(profile: &Path) -> Value {
        let saved = fs::read(profile.join("projects.json"))
            .ok()
            .and_then(|d| serde_json::from_slice::<Value>(&d).ok())
            .unwrap_or_default();
        KEYS.iter()
            .filter(|k| saved[**k].is_string())
            .map(|k| ((*k).to_owned(), saved[*k].clone()))
            .collect::<serde_json::Map<_, _>>()
            .into()
    }
    /// Save the page's list. A new folder must come from the native picker.
    pub fn accept(profile: &Path, prefs: &Value, picked: &HashMap<PathBuf, PathBuf>) -> Result<()> {
        let old = Self::load(profile)?;
        let entries: Vec<Entry> =
            serde_json::from_str(prefs["neural.projects"].as_str().unwrap_or("[]"))?;
        let cwd = Path::new(prefs["neural.cwd"].as_str().unwrap_or(""));
        if !cwd.as_os_str().is_empty() && !entries.iter().any(|e| e.path == cwd) {
            return Err("Projeto desconhecido".into());
        }
        let mut roots = vec![];
        for Entry { path, .. } in &entries {
            let root = match (picked.get(path), old.list().any(|p| p == path)) {
                (Some(root), _) => Some(root.clone()),
                // A disconnected drive keeps the project without authorizing it.
                (None, true) => old
                    .roots
                    .iter()
                    .find(|r| r.0 == *path)
                    .and_then(|r| r.1.clone())
                    .or_else(|| dunce::canonicalize(path).ok()),
                (None, false) => return Err("Escolha a pasta primeiro".into()),
            };
            roots.push((path, root));
        }
        let mut data = json!({"roots":roots});
        for key in KEYS {
            if prefs[key].is_string() {
                data[key] = prefs[key].clone();
            }
        }
        crate::settings::write(&profile.join("projects.json"), &serde_json::to_vec(&data)?)
    }
    pub fn list(&self) -> impl Iterator<Item = &Path> {
        self.entries.iter().map(|e| e.path.as_path())
    }
    pub fn validate(&self, path: &Path) -> Result<PathBuf> {
        if path.is_absolute()
            && self.list().any(|p| p == path)
            && path.is_dir()
            && let Some((_, Some(root))) = self.roots.iter().find(|(key, _)| key == path)
            && dunce::canonicalize(path)? == *root
        {
            return Ok(root.clone());
        }
        Err("Pasta indisponível ou alterada. Selecione a pasta novamente.".into())
    }
    pub fn save(&self, profile: &Path) -> Result<()> {
        fs::create_dir_all(profile)?;
        let data = json!({"neural.projects":serde_json::to_string(&self.entries)?,"neural.cwd":self.current.as_deref().unwrap_or(Path::new("")),"neural.welcomed":"1","roots":self.roots});
        let mut tmp = tempfile::NamedTempFile::new_in(profile)?;
        tmp.write_all(&serde_json::to_vec(&data)?)?;
        tmp.as_file().sync_all()?;
        tmp.persist(profile.join("projects.json"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_page_cannot_link_a_folder_that_was_not_picked() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("perfil");
        let folder = temp.path().join("a");
        fs::create_dir(&folder).unwrap();
        let prefs = json!({"neural.projects":json!([{"path":folder}]).to_string(),"neural.cwd":folder,"neural.welcomed":"1"});
        assert!(Projects::accept(&home, &prefs, &HashMap::new()).is_err());
        let picked = HashMap::from([(folder.clone(), dunce::canonicalize(&folder).unwrap())]);
        Projects::accept(&home, &prefs, &picked).unwrap();
        Projects::accept(&home, &prefs, &HashMap::new()).unwrap();
        assert!(Projects::load(&home).unwrap().validate(&folder).is_ok());
        assert_eq!(Projects::preferences(&home), prefs);
        let mut moved = Projects::load(&home).unwrap();
        moved.roots[0].1 = Some(home.clone());
        assert!(moved.validate(&folder).is_err());
    }
}
