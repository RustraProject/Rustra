use crate::{Error, Profile};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
};

/// A read-only environment snapshot. Only the Dev profile reads the exact
/// project's .env file. Process values win, including explicitly empty values.
/// Never modifies the process environment or prints variable values.
pub struct Environment {
    values: BTreeMap<String, String>,
    local: BTreeSet<String>,
}

fn normalize(key: &str) -> String {
    if cfg!(windows) {
        key.to_ascii_uppercase()
    } else {
        key.to_owned()
    }
}

impl Environment {
    pub fn from_dir(directory: impl AsRef<Path>, profile: Profile) -> Result<Self, Error> {
        let mut values: BTreeMap<_, _> = std::env::vars()
            .map(|(key, value)| (normalize(&key), value))
            .collect();
        let mut local = BTreeSet::new();
        if matches!(profile, Profile::Dev) {
            let path = directory.as_ref().join(".env");
            match fs::symlink_metadata(&path) {
                Ok(meta) if meta.is_file() => {
                    let entries = dotenvy::from_path_iter(&path).map_err(|_| Error::Read(path))?;
                    for entry in entries {
                        let (key, value) = entry.map_err(|_| Error::Dotenv)?;
                        let key = normalize(&key);
                        if !values.contains_key(&key) || local.contains(&key) {
                            local.insert(key.clone());
                            values.insert(key, value);
                        }
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                _ => return Err(Error::Read(path)),
            }
        }
        Ok(Self { values, local })
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(&normalize(key)).map(String::as_str)
    }

    pub fn require(&self, key: &str) -> Result<&str, Error> {
        self.get(key)
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| Error::MissingVariable(key.to_owned()))
    }

    /// True if the effective value came from the local .env file.
    pub fn is_local(&self, key: &str) -> bool {
        self.local.contains(&normalize(key))
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.values.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }
}
