use rustra_config::{Config, Error, Profile};
use serde::Deserialize;

#[derive(Deserialize)]
struct Database {
    url: String,
    pool: usize,
}

#[test]
fn layers_and_redaction() {
    let c = Config::new()
        .overlay("[server]\nport=1001\n[database]\nurl='${DATABASE_URL}'\npool=3")
        .unwrap()
        .overlay("[server]\nport=1002")
        .unwrap()
        .env([
            ("DATABASE_URL", "fake-fixture"),
            ("RUSTRA__SERVER__PORT", "1003"),
        ])
        .args(["--server.port=1004"])
        .unwrap();
    let effective = c.resolve().unwrap();
    assert_eq!(effective.server().port, 1004);
    let db = effective.section::<Database>("database").unwrap();
    assert_eq!(db.pool, 3);
    assert_eq!(db.url, "fake-fixture");
    assert!(!format!("{effective:?}").contains("fake-fixture"));
    assert!(!effective.redacted().contains("fake-fixture"));
    assert!(effective.redacted().contains("1004"));
}

#[test]
fn invalid_values_fail_without_echoing_input() {
    for val in [
        "--server.port=0",
        "--server.port=65536",
        "--server.port=fake-sensitive",
        "--server.shutdown_ms=0",
        "--server.shutdown_ms=-1",
        "--server.porrt=123",
    ] {
        let err = Config::new().args([val]).unwrap().resolve().unwrap_err();
        assert!(!format!("{err:?}").contains("fake-sensitive"));
    }
    assert!(matches!(
        Config::new().overlay("key='${UNSET}'").unwrap().resolve(),
        Err(Error::MissingVariable(_))
    ));
    assert!(Config::new().args(["--bad"]).is_err());
    assert!(Config::new().overlay("[[bad").is_err());
}

#[test]
fn file_profile_and_each_override_take_precedence() {
    use std::fs;
    let dir = std::env::temp_dir().join(format!(
        "rustra-config-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    let load = || Config::from_dir(&dir, Profile::Test).unwrap();
    assert_eq!(load().resolve().unwrap().server().port, 8080);
    fs::write(dir.join("application.toml"), "[server]\nport=1001").unwrap();
    assert_eq!(load().resolve().unwrap().server().port, 1001);
    fs::write(dir.join("application-test.toml"), "[server]\nport=1002").unwrap();
    assert_eq!(load().resolve().unwrap().server().port, 1002);
    assert_eq!(
        load()
            .env([("RUSTRA__SERVER__PORT", "1003")])
            .resolve()
            .unwrap()
            .server()
            .port,
        1003
    );
    for name in ["application-test.toml", "application.toml"] {
        fs::remove_file(dir.join(name)).unwrap();
    }
    fs::remove_dir(dir).unwrap();
}
