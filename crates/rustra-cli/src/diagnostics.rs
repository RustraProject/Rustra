use crate::{Command, catalog::Catalog};
use rustra_config::{Config, Environment, Profile};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, path::Path, process};

fn sources(dir: &Path, text: &mut String) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let file = entry.map_err(|e| e.to_string())?.path();
        if file.is_symlink() {
            continue;
        }
        if file.is_dir() {
            sources(&file, text)?;
        } else if file.extension().is_some_and(|ext| ext == "rs") {
            text.push_str(&fs::read_to_string(&file).map_err(|e| e.to_string())?);
            text.push('\n');
        }
    }
    Ok(())
}

fn cargo(
    root: &Path,
    project: &str,
    errors: &mut Vec<String>,
    warnings: &mut Vec<String>,
) -> Result<Vec<Value>, String> {
    let output = process::Command::new("cargo")
        .current_dir(root)
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .output()
        .map_err(|e| format!("Cannot run cargo metadata: {e}"))?;
    if !output.status.success() {
        return Err("cargo metadata failed. Check Cargo.toml and local paths.".into());
    }
    let data: Value = serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
    let mut edges = Vec::new();
    let mut text = String::new();
    for dir in ["src", "tests", "examples", "benches"] {
        let path = root.join(dir);
        if path.is_dir() {
            sources(&path, &mut text)?;
        }
    }
    for file in ["catalog.rs", "build.rs"] {
        if let Ok(code) = fs::read_to_string(root.join(file)) {
            text.push_str(&code);
        }
    }
    let tokens: BTreeSet<_> = text
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .collect();
    let packages = data["packages"]
        .as_array()
        .ok_or("Missing Cargo package graph")?;
    if !packages.iter().any(|p| p["name"] == project) {
        errors.push("Package name differs from rustra.json".into());
    }
    let mut unused = BTreeSet::new();
    for package in packages {
        for dep in package["dependencies"]
            .as_array()
            .ok_or("Missing dependency metadata")?
        {
            let name = dep["rename"]
                .as_str()
                .or_else(|| dep["name"].as_str())
                .ok_or("Missing name")?;
            edges.push(
                json!({"from":package["name"],"to":dep["name"],"alias":name,"kind":dep["kind"]}),
            );
            if let Some(path) = dep["path"].as_str()
                && !Path::new(path).join("Cargo.toml").is_file()
            {
                errors.push(format!("Missing local dependency {name}"));
            }
            if package["name"] == project && !tokens.contains(name.replace('-', "_").as_str()) {
                unused.insert(format!("Potentially unused dependency {name}"));
            }
        }
    }
    warnings.extend(unused);
    Ok(edges)
}

pub fn report(root: &Path, cmd: Command) -> Result<(u8, Value), String> {
    let app = Catalog::load(root)?;
    let mut errors = app.errors.clone();
    let mut warnings = Vec::new();
    let mut view = json!({});
    if matches!(
        cmd,
        Command::Inspect | Command::Dependencies | Command::Doctor | Command::Architecture(_)
    ) {
        view["modules"] = json!(app.modules);
        view["dependencies"] = json!(cargo(root, &app.project.name, &mut errors, &mut warnings)?);
    }
    if matches!(cmd, Command::Inspect | Command::Routes) {
        view["routes"] = json!(app.routes);
        if app.project.openapi {
            view["routes"]
                .as_array_mut()
                .unwrap()
                .push(json!({"method":"GET","path":"/openapi.json","source":"framework"}));
        }
    }
    if matches!(cmd, Command::Inspect | Command::Doctor) {
        view["project"] = json!(app.project);
    }
    if matches!(cmd, Command::Doctor) {
        let env = Environment::from_dir(root, Profile::Dev);
        let settings = env.as_ref().map_err(ToString::to_string).and_then(|env| {
            Config::from_dir(root, Profile::Dev)
                .and_then(|cfg| cfg.env(env.iter()).resolve())
                .map_err(|error| error.to_string())
        });
        if let Err(e) = settings {
            errors.push(format!("Configuration error: {e}"));
        }
        let mut required = app
            .project
            .required_env
            .iter()
            .map(String::as_str)
            .collect::<BTreeSet<_>>();
        if app.project.database.is_some() {
            required.insert("DATABASE_URL");
        }
        for key in required {
            if env
                .as_ref()
                .is_ok_and(|values| values.require(key).is_err())
            {
                errors.push(format!("Missing environment variable {key}"));
            }
        }
        if let Ok(spec) = app.spec()
            && let Err(e) = rustra_openapi::Contract::parse(spec.to_string().as_bytes())
        {
            errors.push(e);
        }
    }
    view["errors"] = json!(errors);
    view["warnings"] = json!(warnings);
    Ok((u8::from(!errors.is_empty()), view))
}
