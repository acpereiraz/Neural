//! V2 stores its project list as a JSON string and its resolved roots separately.
use crate::engine::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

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
    pub fn current(&self) -> Option<&Path> {
        self.current.as_deref()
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
    pub fn picked(&mut self, path: &Path) -> Result<()> {
        if !path.is_absolute() || !path.is_dir() {
            return Err("Pasta inválida".into());
        }
        let root = dunce::canonicalize(path)?;
        let entry = self
            .entries
            .iter()
            .position(|e| e.path == path)
            .map(|i| self.entries.remove(i))
            .unwrap_or_else(|| Entry {
                path: path.to_owned(),
                metadata: Default::default(),
            });
        self.entries.insert(0, entry);
        self.roots.retain(|(key, _)| key != path);
        self.roots.push((path.to_owned(), Some(root)));
        self.current = Some(path.into());
        Ok(())
    }
    pub fn activate(&mut self, path: &Path) -> Result<()> {
        self.validate(path)?;
        self.current = Some(path.into());
        Ok(())
    }
    pub fn forget(&mut self, path: &Path) {
        self.entries.retain(|e| e.path != path);
        self.roots.retain(|(key, _)| key != path);
        if self.current() == Some(path) {
            self.current = None;
        }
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
    fn remember_validate_and_forget() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("Exemplo");
        fs::create_dir(&project).unwrap();
        let profile = tmp.path().join("perfil");
        let mut state = Projects::load(&profile).unwrap();
        assert!(state.activate(&project).is_err());
        state.picked(&project).unwrap();
        state.save(&profile).unwrap();
        let mut restored = Projects::load(&profile).unwrap();
        assert_eq!(restored.current(), Some(project.as_path()));
        assert!(restored.validate(&project).is_ok());
        restored.roots[0].1 = Some(profile.clone());
        assert!(restored.validate(&project).is_err());
        restored.forget(&project);
        restored.save(&profile).unwrap();
        assert!(Projects::load(&profile).unwrap().current().is_none());
        assert!(project.exists());
    }
}
