use rustra_config::{Config, Environment, Profile};
use std::fs;

#[test]
fn local_values_are_scoped_and_never_mutate_the_process() {
    let dir = tempfile::tempdir().unwrap();
    let key = "RUSTRA_FIXTURE_LOCAL_UNIQUE_KEY";
    fs::write(
        dir.path().join(".env"),
        format!("{key}=local\nPATH=dummy\nRUSTRA__SERVER__PORT=8421\n"),
    )
    .unwrap();
    let dev = Environment::from_dir(dir.path(), Profile::Dev).unwrap();
    assert_eq!(dev.require(key).unwrap(), "local");
    assert!(dev.is_local(key));
    assert!(!dev.is_local("PATH"));
    assert_eq!(dev.get("PATH"), std::env::var("PATH").ok().as_deref());
    assert_eq!(
        Config::new()
            .env(dev.iter())
            .resolve()
            .unwrap()
            .server()
            .port,
        8421
    );
    assert!(std::env::var_os(key).is_none());
    for profile in [Profile::Test, Profile::Prod] {
        assert!(
            Environment::from_dir(dir.path(), profile)
                .unwrap()
                .require(key)
                .is_err()
        );
    }
    let nested = dir.path().join("nested");
    fs::create_dir(&nested).unwrap();
    assert!(
        Environment::from_dir(nested, Profile::Dev)
            .unwrap()
            .get(key)
            .is_none()
    );
}

#[test]
fn malformed_dotenv_does_not_expose_values() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(".env"), "broken line SENSITIVE").unwrap();
    let failure = Environment::from_dir(dir.path(), Profile::Dev)
        .err()
        .unwrap()
        .to_string();
    assert!(failure.contains(".env"));
    assert!(!failure.contains("SENSITIVE"));
    assert!(Environment::from_dir(dir.path(), Profile::Prod).is_ok());
}
