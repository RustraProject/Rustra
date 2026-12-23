use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{ErrorKind, Write},
    path::{Component, Path, PathBuf},
};

/// All generators share the same collision checks, including previews.
#[derive(Default)]
pub struct Plan(BTreeMap<PathBuf, String>);

impl Plan {
    pub fn add(&mut self, path: impl Into<PathBuf>, text: impl Into<String>) {
        self.0.insert(path.into(), text.into());
    }

    pub fn apply(self, root: &Path, preview: bool) -> Result<Value, String> {
        let mut files = Vec::new();
        let mut pending = Vec::new();
        for (relative, text) in self.0 {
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
            let action = match fs::read(&target) {
                Ok(data) if data == text.as_bytes() => "unchanged",
                Ok(_) => return Err(format!("Refusing to overwrite {}", target.display())),
                Err(e) if e.kind() == ErrorKind::NotFound => "create",
                Err(e) => return Err(format!("{}: {e}", target.display())),
            };
            let mut item = json!({"path":target,"action":action});
            if preview {
                item["content"] = json!(text);
            }
            files.push(item);
            if action == "create" {
                pending.push((target, text));
            }
        }
        if !preview {
            for (target, text) in pending {
                fs::create_dir_all(target.parent().unwrap())
                    .and_then(|_| fs::File::create_new(&target))
                    .and_then(|mut f| f.write_all(text.as_bytes()))
                    .map_err(|e| format!("{}: {e}", target.display()))?;
            }
        }
        Ok(json!({"preview":preview,"files":files}))
    }
}
