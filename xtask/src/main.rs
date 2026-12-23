use serde_json::Value;
use std::{
    collections::HashMap,
    process::{Command, ExitCode},
};

fn main() -> ExitCode {
    let result = match std::env::args().nth(1).as_deref() {
        Some("verify") => verify(),
        Some("architecture") => architecture(),
        _ => Err("Usage: cargo xtask verify|architecture".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn cargo(args: &[&str]) -> Command {
    eprintln!("> cargo {}", args.join(" "));
    let mut cmd = Command::new("cargo");
    cmd.args(args);
    cmd
}
fn run(args: &[&str]) -> Result<(), String> {
    let ok = cargo(args).status().map_err(|e| e.to_string())?.success();
    if ok {
        Ok(())
    } else {
        Err(format!("Failed: cargo {}", args.join(" ")))
    }
}
fn capture(args: &[&str]) -> Result<String, String> {
    let output = cargo(args).output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    String::from_utf8(output.stdout).map_err(|e| e.to_string())
}

fn verify() -> Result<(), String> {
    run(&["fmt", "--all", "--", "--check"])?;
    architecture()?;
    for line in [
        "check --workspace --all-targets",
        "clippy --workspace --all-targets --all-features -- -D warnings",
        "test --workspace",
        "test --workspace --doc",
        "check -p rustra --no-default-features",
        "test -p rustra --no-default-features --features web",
        "test -p rustra --no-default-features --features di",
        "test -p rustra --no-default-features --features macros",
        "test -p rustra --no-default-features --features validation",
        "test -p rustra --no-default-features --features postgres",
        "test -p rustra --no-default-features --features orm",
        "test -p rustra --no-default-features --features openapi",
        "test -p rustra --no-default-features --features security",
        "test -p rustra --no-default-features --features observability",
        "check -p rustra --no-default-features --features cache",
        "check -p rustra --no-default-features --features redis",
        "check -p rustra --no-default-features --features mysql",
        "check -p rustra --no-default-features --features sqlite",
        "check -p rustra --no-default-features --features mongodb",
        "check -p rustra --no-default-features --features search",
        "check -p rustra --no-default-features --features events",
        "check -p rustra --no-default-features --features outbox",
        "check -p rustra --no-default-features --features kafka",
        "check -p rustra --no-default-features --features rabbitmq",
        "check -p rustra --no-default-features --features nats",
        "check -p rustra --no-default-features --features realtime",
        "check -p rustra --no-default-features --features sse",
        "check -p rustra --no-default-features --features websocket",
        "check -p rustra --no-default-features --features grpc",
        "check -p rustra --no-default-features --features graphql",
        "test --workspace --all-features",
        "doc --workspace --no-deps --all-features",
    ] {
        let mut args = line.split_whitespace().collect::<Vec<_>>();
        args.insert(1, "--locked");
        run(&args)?;
    }
    for profile in ["minimal", "default", "web", "observability"] {
        let path = format!("fixtures/{profile}/Cargo.toml");
        run(&[
            "check",
            "--locked",
            "--manifest-path",
            &path,
            "--target-dir",
            "target/consumers",
        ])?;
        let tree = capture(&[
            "tree",
            "--locked",
            "--manifest-path",
            &path,
            "-e",
            "normal",
            "--prefix",
            "none",
        ])?;
        for dep in tree
            .lines()
            .filter_map(|line| line.split_whitespace().next())
        {
            if [
                "sqlx",
                "openidconnect",
                "jsonwebtoken",
                "rustra-cache",
                "rustra-storage",
                "diesel",
                "sea-orm",
                "rdkafka",
                "rskafka",
                "amqprs",
                "async-nats",
                "rustra-events",
                "rustra-outbox",
                "rustra-brokers",
                "rustra-realtime",
                "async-graphql",
                "tokio-tungstenite",
                "redis",
                "egui",
                "rustra-macros",
                "mongodb",
            ]
            .contains(&dep)
                || (profile != "observability" && matches!(dep, "opentelemetry" | "prometheus"))
                || (profile == "minimal"
                    && matches!(dep, "tokio" | "axum" | "hyper" | "rustra-web"))
            {
                return Err(format!("{profile} unexpectedly depends on {dep}"));
            }
        }
    }
    messaging_consumer()?;
    realtime_consumer()
}

fn realtime_consumer() -> Result<(), String> {
    let path = "fixtures/realtime/Cargo.toml";
    run(&[
        "check",
        "--locked",
        "--manifest-path",
        path,
        "--target-dir",
        "target/consumers",
        "--all-targets",
        "--all-features",
    ])?;
    run(&["fmt", "--manifest-path", path, "--", "--check"])?;
    for feature in ["realtime", "sse", "websocket", "grpc", "graphql"] {
        let tree = capture(&[
            "tree",
            "--locked",
            "--manifest-path",
            path,
            "--features",
            feature,
            "-e",
            "normal,build",
            "--prefix",
            "none",
        ])?;
        let names = tree
            .lines()
            .filter_map(|line| line.split_whitespace().next())
            .collect::<std::collections::HashSet<_>>();
        for (dep, enabled) in [
            ("rustra-realtime", true),
            ("rustra-security", true),
            ("rustra-observability", true),
            ("async-graphql", feature == "graphql"),
            ("tokio-tungstenite", feature == "websocket"),
            ("tonic-prost-build", feature == "grpc"),
            ("protox", feature == "grpc"),
            ("sqlx", false),
            ("rustra-brokers", false),
            ("mongodb", false),
        ] {
            if names.contains(dep) != enabled {
                return Err(format!(
                    "Unexpected dependency selection for {feature} and {dep}"
                ));
            }
        }
    }
    Ok(())
}

fn messaging_consumer() -> Result<(), String> {
    let manifest = "fixtures/messaging/Cargo.toml";
    run(&[
        "check",
        "--locked",
        "--manifest-path",
        manifest,
        "--target-dir",
        "target/consumers",
        "--all-features",
    ])?;
    for (feature, expected) in [
        ("events", None),
        ("outbox", Some("sqlx")),
        ("nats", Some("async-nats")),
        ("kafka", Some("rskafka")),
        ("rabbitmq", Some("amqprs")),
    ] {
        let tree = capture(&[
            "tree",
            "--locked",
            "--manifest-path",
            manifest,
            "--features",
            feature,
            "-e",
            "normal",
            "--prefix",
            "none",
        ])?;
        let names = tree
            .lines()
            .filter_map(|line| line.split_whitespace().next())
            .collect::<std::collections::HashSet<_>>();
        for driver in [
            "sqlx",
            "rskafka",
            "amqprs",
            "async-nats",
            "rustra-web",
            "redis",
            "diesel",
            "sea-orm",
        ] {
            if names.contains(driver) != (Some(driver) == expected) {
                return Err(format!(
                    "Unexpected dependency selection for {feature} and {driver}"
                ));
            }
        }
    }
    Ok(())
}

fn allowed(from: &str, to: &str) -> bool {
    if !from.starts_with("rustra-") || !to.starts_with("rustra") {
        return true;
    }
    if matches!(to, "rustra" | "rustra-cli") {
        return false;
    }
    match from {
        "rustra-core" | "rustra-macros" | "rustra-events" => false,
        "rustra-realtime" => matches!(
            to,
            "rustra-security" | "rustra-observability" | "rustra-error"
        ),
        "rustra-brokers" => to == "rustra-events",
        "rustra-outbox" => matches!(to, "rustra-events" | "rustra-sqlx"),
        "rustra-config" | "rustra-context" | "rustra-di" => to == "rustra-core",
        "rustra-web" => matches!(
            to,
            "rustra-core"
                | "rustra-context"
                | "rustra-config"
                | "rustra-error"
                | "rustra-validation"
        ),
        _ => true,
    }
}

fn architecture() -> Result<(), String> {
    let raw = capture(&[
        "metadata",
        "--format-version",
        "1",
        "--locked",
        "--all-features",
    ])?;
    let meta: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    let names: HashMap<_, _> = meta["packages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p["id"].as_str().unwrap(), p["name"].as_str().unwrap()))
        .collect();
    let mut features = meta["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "rustra")
        .unwrap()["features"]
        .as_object()
        .unwrap()
        .keys();
    if let Some(missing) = features.find(|f| {
        !matches!(
            f.as_str(),
            "default"
                | "web"
                | "di"
                | "macros"
                | "validation"
                | "postgres"
                | "orm"
                | "openapi"
                | "security"
                | "observability"
                | "cache"
                | "redis"
                | "mysql"
                | "sqlite"
                | "mongodb"
                | "search"
                | "events"
                | "outbox"
                | "kafka"
                | "rabbitmq"
                | "nats"
                | "realtime"
                | "sse"
                | "websocket"
                | "grpc"
                | "graphql"
        )
    }) {
        return Err(format!("Add feature coverage for {missing}"));
    }
    for node in meta["resolve"]["nodes"].as_array().unwrap() {
        let from = names[node["id"].as_str().unwrap()];
        for dep in node["deps"].as_array().unwrap() {
            let to = names[dep["pkg"].as_str().unwrap()];
            if dep["dep_kinds"]
                .as_array()
                .unwrap()
                .iter()
                .all(|d| d["kind"] == "dev")
            {
                if from.starts_with("rustra") {
                    eprintln!("dev: {from} -> {to}");
                }
            } else if !allowed(from, to) {
                return Err(format!("Forbidden dependency: {from} -> {to}"));
            }
        }
    }
    Ok(())
}

#[test]
fn rejects_back_edges() {
    assert!(allowed("rustra-web", "rustra-core"));
    assert!(allowed("rustra-realtime", "rustra-security"));
    assert!(!allowed("rustra-web", "rustra-realtime"));
    assert!(!allowed("rustra-realtime", "rustra-sqlx"));
    assert!(!allowed("rustra-core", "rustra-web"));
    assert!(!allowed("rustra-di", "rustra"));
    assert!(allowed("rustra-outbox", "rustra-events"));
    assert!(!allowed("rustra-events", "rustra-brokers"));
    assert!(!allowed("rustra-brokers", "rustra-sqlx"));
}
