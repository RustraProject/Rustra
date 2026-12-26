use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{ErrorKind, Write},
    path::{Component, Path, PathBuf},
};

/// All generators share the same collision checks, including previews.
#[derive(Default)]
pub struct Plan(BTreeMap<PathBuf, PlannedFile>);

struct PlannedFile {
    text: String,
    private: bool,
}

impl Plan {
    pub fn add(&mut self, path: impl Into<PathBuf>, text: impl Into<String>) {
        self.0.insert(
            path.into(),
            PlannedFile {
                text: text.into(),
                private: false,
            },
        );
    }

    /// Resolve credentials only for a new file, after every path has passed preflight.
    pub fn local_environment(&mut self, text: String) {
        self.0.insert(
            ".env".into(),
            PlannedFile {
                text,
                private: true,
            },
        );
    }

    pub fn apply(self, root: &Path, preview: bool) -> Result<Value, String> {
        let mut files = Vec::new();
        let mut pending = Vec::new();
        for (relative, PlannedFile { text, private }) in self.0 {
            if relative
                .components()
                .any(|c| !matches!(c, Component::Normal(_)))
            {
                return Err("Invalid output path".into());
            }
            let target = root.join(&relative);
            for ancestor in target.ancestors() {
                match fs::symlink_metadata(ancestor) {
                    Ok(meta) if meta.is_symlink() => {
                        return Err(format!("Refusing symlink {}", ancestor.display()));
                    }
                    Ok(meta) if ancestor != target && !meta.is_dir() => {
                        return Err(format!("Expected directory {}", ancestor.display()));
                    }
                    Ok(_) => (),
                    Err(e) if e.kind() == ErrorKind::NotFound => (),
                    Err(e) => return Err(format!("{}: {e}", ancestor.display())),
                }
                if ancestor == root {
                    break;
                }
            }
            let action = if private {
                match fs::symlink_metadata(&target) {
                    Ok(meta) if meta.is_file() => "unchanged",
                    Ok(_) => return Err(format!("Expected file {}", target.display())),
                    Err(e) if e.kind() == ErrorKind::NotFound => "create",
                    Err(e) => return Err(format!("{}: {e}", target.display())),
                }
            } else {
                match fs::read(&target) {
                    Ok(data) if data == text.as_bytes() => "unchanged",
                    Ok(_) => return Err(format!("Refusing to overwrite {}", target.display())),
                    Err(e) if e.kind() == ErrorKind::NotFound => "create",
                    Err(e) => return Err(format!("{}: {e}", target.display())),
                }
            };
            let mut item = json!({"path":target,"action":action});
            if private {
                item["private"] = json!(true);
            } else if preview {
                item["content"] = json!(text);
            }
            files.push(item);
            if action == "create" {
                pending.push((target, text, private));
            }
        }
        if !preview {
            for (target, text, private) in pending {
                let text = if private {
                    crate::development::private_env(&text)?
                } else {
                    text
                };
                let mut file = fs::OpenOptions::new();
                file.create_new(true).write(true);
                if private {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::OpenOptionsExt;
                        file.mode(0o600);
                    }
                }
                fs::create_dir_all(target.parent().unwrap())
                    .and_then(|_| file.open(&target))
                    .and_then(|mut f| f.write_all(text.as_bytes()))
                    .map_err(|e| format!("{}: {e}", target.display()))?;
            }
        }
        Ok(json!({"preview":preview,"files":files}))
    }
}
