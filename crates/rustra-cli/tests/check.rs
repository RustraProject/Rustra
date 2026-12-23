use serde_json::{Value, json};
use std::{fs, process::Command};

fn sample() -> Value {
    json!({"openapi":"3.0.3","info":{"title":"users","version":"1"},"paths":{"/users":{
        "post":{"operationId":"create_user","requestBody":{"content":{"application/json":{"schema":{"type":"object","properties":{"name":{"type":"string"},"id":{"type":"integer"}},"required":["name"]}}}},"responses":{"201":{"description":"created"}}}
    }}})
}

#[test]
fn actual_exit_codes_and_diagnostic_locations() {
    let dir = std::env::temp_dir().join(format!(
        "rustra آزمون {}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    let old = sample();
    fs::write(dir.join("old.json"), old.to_string()).unwrap();
    let check = |data: &str, code: i32, needle: &str| {
        fs::write(dir.join("new.json"), data).unwrap();
        let r = Command::new(env!("CARGO_BIN_EXE_rustra"))
            .current_dir(&dir)
            .args([
                "api",
                "check",
                "--baseline",
                "old.json",
                "--current",
                "new.json",
            ])
            .output()
            .unwrap();
        let output = format!(
            "{}{}",
            String::from_utf8_lossy(&r.stdout),
            String::from_utf8_lossy(&r.stderr)
        );
        assert_eq!(r.status.code(), Some(code), "{output}");
        assert!(output.contains(needle), "{output}");
    };
    check(&old.to_string(), 0, "Compatible");
    let mut new = old.clone();
    new["paths"]["/users"]["post"]["parameters"] =
        json!([{"name":"tag","in":"query","required":false,"schema":{"type":"string"}}]);
    check(&new.to_string(), 0, "Compatible");
    new["paths"]["/users"]["post"]["parameters"][0]["required"] = json!(true);
    check(&new.to_string(), 1, "/parameters");
    let mut new = old.clone();
    new["paths"] = json!({});
    check(&new.to_string(), 1, "/paths/~1users");
    let input = "/paths/~1users/post/requestBody/content/application~1json/schema";
    let mut new = old.clone();
    new.pointer_mut(input).unwrap()["properties"]["opt"] = json!({"type":"boolean"});
    check(&new.to_string(), 0, "Compatible");
    new.pointer_mut(input).unwrap()["required"] = json!(["name", "opt"]);
    check(&new.to_string(), 1, "/required/opt");
    let mut new = old.clone();
    new.pointer_mut(input).unwrap()["properties"]["id"]["type"] = json!("string");
    check(&new.to_string(), 1, "/properties/id/type");
    let mut new = old.clone();
    new.pointer_mut(input).unwrap()["properties"]["name"]["maxLength"] = json!(50);
    check(&new.to_string(), 2, "maxLength");
    check("{", 2, "Invalid JSON");
    check("{}", 2, "Invalid OpenAPI");
    fs::remove_file(dir.join("new.json")).unwrap();
    let missing = Command::new(env!("CARGO_BIN_EXE_rustra"))
        .current_dir(&dir)
        .args([
            "api",
            "check",
            "--baseline",
            "old.json",
            "--current",
            "new.json",
        ])
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("new.json"));
    fs::remove_file(dir.join("old.json")).unwrap();
    fs::remove_dir(dir).unwrap();
}
