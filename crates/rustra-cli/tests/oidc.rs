use serde_json::Value;
use std::{fs, process::Command};

#[test]
fn enterprise_never_enables_public_docs_implicitly() {
    let base = tempfile::tempdir().unwrap();
    for (name, auth, expected) in [("plain", false, false), ("private", true, true)] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustra"));
        cmd.current_dir(base.path())
            .args(["new", name, "--template", "enterprise"]);
        if auth {
            cmd.args(["--auth", "oidc"]);
        }
        assert!(cmd.output().unwrap().status.success());
        let project: Value =
            serde_json::from_slice(&fs::read(base.path().join(name).join("rustra.json")).unwrap())
                .unwrap();
        assert_eq!(project["openapi"], expected);
    }
}

#[test]
fn oidc_generates_protected_handlers_and_private_api() {
    let base = tempfile::tempdir().unwrap();
    let app = base.path().join("protected");
    let run = |dir: &std::path::Path, args: &[&str], expected: i32| {
        let out = Command::new(env!("CARGO_BIN_EXE_rustra"))
            .args(args)
            .arg("--json")
            .current_dir(dir)
            .env_remove("RUSTRA_OIDC_ISSUER")
            .env_remove("RUSTRA_OIDC_AUDIENCE")
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(expected),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    run(
        base.path(),
        &["new", "protected", "--openapi", "--auth", "oidc"],
        0,
    );
    assert_eq!(run(&app, &["doctor"], 0)["errors"], serde_json::json!([]));
    fs::rename(app.join(".env"), app.join(".env.saved")).unwrap();
    let doctor = run(&app, &["doctor"], 1);
    for key in ["RUSTRA_OIDC_ISSUER", "RUSTRA_OIDC_AUDIENCE"] {
        assert!(doctor["errors"].to_string().contains(key));
    }
    run(&app, &["generate", "resource", "product"], 0);
    run(&app, &["api", "export"], 0);
    let spec: Value =
        serde_json::from_slice(&fs::read(app.join("api/openapi.json")).unwrap()).unwrap();
    assert_eq!(
        spec["components"]["securitySchemes"]["bearerAuth"]["scheme"],
        "bearer"
    );
    assert_eq!(
        spec["paths"]["/products"]["post"]["x-rustra-policy"]["roles"][0],
        "writer"
    );
    assert_eq!(
        spec["paths"]["/products"]["get"]["x-rustra-policy"]["scopes"][0],
        "rustra.access"
    );
}
