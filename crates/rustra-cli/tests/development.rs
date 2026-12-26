use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn new(root: &Path, name: &str, flags: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_rustra"))
        .current_dir(root)
        .args(["new", name, "--json"])
        .args(flags)
        .output()
        .unwrap();
    assert!(output.status.success(), "CLI failed for {flags:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn local_files_match_every_combination() {
    let dir = tempfile::tempdir().unwrap();
    for bits in 0..32 {
        let name = format!("app-{bits}");
        let mut flags = Vec::new();
        let mut selected = Vec::new();
        let presets = [
            (1, ["--database", "postgres"], "postgres", "DATABASE_URL"),
            (2, ["--cache", "redis"], "redis", "REDIS_URL"),
            (4, ["--auth", "oidc"], "keycloak", "RUSTRA_OIDC_ISSUER"),
        ];
        for (mask, options, service, _) in presets {
            if bits & mask != 0 {
                flags.extend(options);
                selected.push(service);
            }
        }
        let docker = bits & 8 != 0;
        if docker {
            flags.push("--docker");
        }
        if bits & 16 != 0 {
            flags.push("--openapi");
        }
        let app = dir.path().join(&name);
        let mut dry = flags.clone();
        dry.push("--dry-run");
        let preview = new(dir.path(), &name, &dry);
        assert!(!app.exists());
        let created = new(dir.path(), &name, &flags);
        assert_eq!(preview["development"], created["development"]);
        assert_eq!(
            created["development"]["services"],
            serde_json::json!(selected)
        );
        assert_eq!(created["development"]["auto_start"], !selected.is_empty());
        for result in [&preview, &created] {
            let item = result["files"]
                .as_array()
                .unwrap()
                .iter()
                .find(|f| Path::new(f["path"].as_str().unwrap()).file_name().unwrap() == ".env")
                .unwrap();
            assert!(item["private"] == true && item.get("content").is_none());
        }
        let env = fs::read_to_string(app.join(".env")).unwrap();
        let sample = fs::read_to_string(app.join(".env.example")).unwrap();
        let compose = fs::read_to_string(app.join("compose.yaml")).unwrap_or_default();
        assert_eq!(!compose.is_empty(), docker || !selected.is_empty());
        assert_eq!(app.join("Dockerfile").exists(), docker);
        assert_eq!(app.join("src/local.rs").exists(), !selected.is_empty());
        assert_eq!(app.join("dev/rustra-realm.json").exists(), bits & 4 != 0);
        for (mask, _, service, key) in presets {
            assert_eq!(
                compose.contains(&format!("  {service}:\n")),
                bits & mask != 0
            );
            assert_eq!(env.contains(key), bits & mask != 0);
            assert_eq!(sample.contains(key), bits & mask != 0);
        }
        assert!(
            fs::read_to_string(app.join(".gitignore"))
                .unwrap()
                .lines()
                .any(|s| s == ".env")
        );
        if docker {
            assert!(
                fs::read_to_string(app.join(".dockerignore"))
                    .unwrap()
                    .contains(".env*")
            );
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(app.join(".env")).unwrap().permissions().mode() & 0o077,
                0
            );
        }
    }
}

#[test]
fn credentials_are_unique_and_replay_is_private() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let flags = [
        "--database",
        "postgres",
        "--cache",
        "redis",
        "--auth",
        "oidc",
        "--no-auto-start",
    ];
    let result = new(root, "first", &flags);
    assert_eq!(result["development"]["auto_start"], false);
    new(root, "second", &flags);
    let path = root.join("first/.env");
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("RUSTRA_DEV_COMPOSE=0"));
    let other = fs::read_to_string(root.join("second/.env")).unwrap();
    for key in [
        "RUSTRA_LOCAL_SECRET=",
        "RUSTRA_LOCAL_PG_PASSWORD=",
        "RUSTRA_LOCAL_REDIS_PASSWORD=",
    ] {
        let value = text.lines().find_map(|s| s.strip_prefix(key)).unwrap();
        assert!(value.len() == 64 && !other.contains(value) && !result.to_string().contains(value));
    }
    fs::write(&path, "USER_DEFINED=keep-private").unwrap();
    let replay = new(root, "first", &flags);
    assert!(
        replay["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["action"] == "unchanged")
    );
    let mut dry = flags.to_vec();
    dry.push("--dry-run");
    assert!(
        !new(root, "first", &dry)
            .to_string()
            .contains("keep-private")
    );
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        "USER_DEFINED=keep-private"
    );
}
