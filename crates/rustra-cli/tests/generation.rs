use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn cli(dir: &Path, args: &[&str], expected: i32) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_rustra"))
        .args(args)
        .arg("--json")
        .current_dir(dir)
        .env_remove("DATABASE_URL")
        .env_remove("RUSTRA_TEST_DATABASE_URL")
        .env_remove("RUSTRA__SERVER__PORT")
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        output.status.code(),
        Some(expected),
        "{args:?} {out} {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("Expected JSON for {args:?}, got {out}"))
}

#[test]
fn preview_help_names_and_storage_presets() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    assert!(
        cli(root, &["--help"], 0)["help"]
            .as_str()
            .unwrap()
            .contains("generate")
    );
    assert!(
        cli(root, &["generate", "--help"], 0)["help"]
            .as_str()
            .unwrap()
            .contains("--from-table")
    );
    cli(root, &["new", "bad name"], 2);
    cli(root, &["new", "service", "--database", "unknown"], 2);
    let combined = cli(
        root,
        &[
            "new",
            "service",
            "--database",
            "postgres",
            "--cache",
            "redis",
            "--auth",
            "oidc",
            "--openapi",
            "--docker",
            "--preview",
        ],
        0,
    );
    assert_eq!(combined["preview"], true);
    for marker in [
        "REDIS_URL",
        "RUSTRA_OIDC_ISSUER",
        "DATABASE_URL",
        "Dockerfile",
    ] {
        assert!(combined.to_string().contains(marker));
    }
    cli(root, &["new", "service", "--cache", "unknown"], 2);
    let preview = cli(root, &["new", "service", "--preview", "--docker"], 0);
    assert!(preview["preview"] == true && preview.to_string().contains("Dockerfile"));
    assert_eq!(fs::read_dir(root).unwrap().count(), 0);
    fs::create_dir(root.join("owned")).unwrap();
    fs::write(root.join("owned/notes"), "kept").unwrap();
    cli(root, &["new", "owned"], 2);
    assert!(!root.join("owned/Cargo.toml").exists());
}

#[test]
fn replay_and_collision_are_safe_before_any_write() {
    let temp = tempfile::tempdir().unwrap();
    let root = &temp.path().join("سرویس آزمایشی");
    let new = ["new", "سرویس آزمایشی", "--name", "my-service"];
    cli(temp.path(), &new, 0);
    let replay = cli(temp.path(), &new, 0);
    assert!(
        replay["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["action"] == "unchanged")
    );
    for name in ["../oops", "fn", "gen", "bad-name", "a__b"] {
        cli(root, &["generate", "controller", name], 2);
    }
    cli(root, &["generate", "resource", "app_state"], 2);
    let dir = root.join("src/modules/product");
    cli(root, &["generate", "resource", "product", "--dry-run"], 0);
    assert!(!dir.exists());
    cli(root, &["generate", "service", "product"], 0);
    fs::write(dir.join("service.rs"), "// custom code").unwrap();
    for args in [
        &["generate", "resource", "product"],
        &["generate", "service", "product"],
    ] {
        assert!(cli(root, args, 2).to_string().contains("overwrite"));
    }
    assert_eq!(
        fs::read_to_string(dir.join("service.rs")).unwrap(),
        "// custom code"
    );
    assert!(!dir.join("entity.rs").exists());
    fs::write(root.join("src/main.rs"), "// handwritten").unwrap();
    cli(temp.path(), &new, 2);
    assert_eq!(
        fs::read_to_string(root.join("src/main.rs")).unwrap(),
        "// handwritten"
    );
    cli(root, &["generate", "controller", "order"], 0);
    cli(root, &["generate", "resource", "order"], 0);
    cli(root, &["generate", "controller", "orders"], 2);
    assert!(!root.join("src/modules/orders").exists());
}

#[test]
fn doctor_distinguishes_warnings_configuration_and_bad_graphs() {
    let temp = tempfile::tempdir().unwrap();
    let root = &temp.path().join("example");
    cli(
        temp.path(),
        &[
            "new",
            "example",
            "--template",
            "modular",
            "--database",
            "postgres",
        ],
        0,
    );
    let manifest = root.join("Cargo.toml");
    let data = fs::read_to_string(&manifest).unwrap();
    fs::write(manifest, format!("{data}\nunused_probe = \"1\"\n")).unwrap();
    let graph = cli(root, &["architecture", "check"], 0);
    assert!(graph["warnings"].to_string().contains("unused_probe"));
    assert!(graph["dependencies"].to_string().contains("rustra"));
    assert_eq!(graph["modules"][1]["requires"], json!(["hello"]));
    assert_eq!(cli(root, &["doctor"], 0)["errors"], json!([]));
    fs::rename(root.join(".env"), root.join(".env.saved")).unwrap();
    fs::write(root.join("application.toml"), "[server]\nport=0").unwrap();
    let doctor = cli(root, &["doctor"], 1);
    assert!(doctor["errors"].to_string().contains("DATABASE_URL"));
    assert!(doctor["errors"].to_string().contains("Configuration error"));
    cli(
        root,
        &["generate", "entity", "record", "--from-table", "records"],
        2,
    );
    for (name, layer, requires) in [
        ("hello", "domain", vec!["welcome", "missing"]),
        ("welcome", "feature", vec!["hello"]),
    ] {
        let dir = root.join("src/modules").join(name);
        fs::write(
            dir.join("module.json"),
            json!({"name":name,"layer":layer,"requires":requires,"provides":["shared"]})
                .to_string(),
        )
        .unwrap();
        let param = if name == "hello" { "id" } else { "other" };
        fs::write(dir.join("controller.json"),json!([{"path":format!("/items/{{{param}}}"),"method":"GET","operation":{"operationId":name}}]).to_string()).unwrap();
    }
    let errors = cli(root, &["architecture", "check"], 1)["errors"].to_string();
    for expected in [
        "cycle",
        "Conflicting provider",
        "Layer violation",
        "duplicate route",
        "Missing dependency",
    ] {
        assert!(errors.contains(expected), "{errors}");
    }
}

#[test]
fn export_is_repeatable_and_keeps_existing_api_interface() {
    let temp = tempfile::tempdir().unwrap();
    let root = &temp.path().join("shop");
    cli(temp.path(), &["new", "shop", "--openapi"], 0);
    cli(root, &["generate", "resource", "product"], 0);
    let export = cli(root, &["api", "export"], 0);
    assert_eq!(export["files"].as_array().unwrap().len(), 5);
    let path = root.join("api/openapi.json");
    let spec: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        spec["paths"]["/products"]["post"]["operationId"],
        "create_product"
    );
    cli(
        root,
        &[
            "api",
            "export",
            "--input",
            "api/openapi.json",
            "--out",
            "api",
        ],
        0,
    );
    fs::write(&path, "manual").unwrap();
    cli(root, &["api", "export"], 2);
    assert_eq!(fs::read_to_string(path).unwrap(), "manual");
}

#[cfg(unix)]
#[test]
fn linked_output_is_rejected() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("sample");
    cli(temp.path(), &["new", "sample"], 0);
    let outside = temp.path().join("external");
    fs::create_dir(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("migrations")).unwrap();
    cli(&root, &["generate", "migration", "create_users"], 2);
    assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
}
