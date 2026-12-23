use axum::body::Body;
use rustra::openapi::{Api, Contract, Impact, compare};
use rustra::web::http::Method;
use rustra_test::{TestApp, request};
use serde_json::json;

#[tokio::test]
async fn documentation_requires_explicit_opt_in() {
    let app = TestApp::new(users::app().into_router());
    for path in ["/docs", "/openapi.json", "/docs/ui.js"] {
        app.send(request("GET", path).body(Body::empty()).unwrap())
            .await
            .assert_status(404);
    }
}

#[test]
fn rejects_broken_schema_and_route_metadata() {
    let (_, spec) = users::contract::build().unwrap();
    let mut broken = spec.value().clone();
    broken["paths"]["/users/{id}"]["get"]["parameters"] = json!([]);
    assert!(Contract::parse(&serde_json::to_vec(&broken).unwrap()).is_err());
    let mut broken = spec.value().clone();
    broken["components"]["schemas"]
        .as_object_mut()
        .unwrap()
        .remove("User");
    assert!(Contract::parse(&serde_json::to_vec(&broken).unwrap()).is_err());
    let pair = Api::<()>::new("test", "1", json!({}))
        .operation(Method::GET, "/users/{id}", || async {}, json!({}))
        .unwrap()
        .operation(Method::GET, "/users/{user}", || async {}, json!({}));
    assert!(pair.is_err());
}

#[test]
fn checks_path_id_changes_and_optional_properties() {
    let (_, spec) = users::contract::build().unwrap();
    let mut changed = spec.value().clone();
    changed["paths"]["/users/{id}"]["get"]["parameters"][0]["schema"] = json!({"type":"string"});
    let after = Contract::parse(&serde_json::to_vec(&changed).unwrap()).unwrap();
    assert!(
        compare(&spec, &after)
            .iter()
            .any(|change| change.impact == Impact::Breaking
                && change.location.ends_with("/id/schema/type"))
    );
    let mut added = spec.value().clone();
    added["info"]["version"] = json!("0.1.1");
    added["components"]["schemas"]["CreateUser"]["properties"]["nickname"] =
        json!({"type":"string"});
    let after = Contract::parse(&serde_json::to_vec(&added).unwrap()).unwrap();
    assert!(compare(&spec, &after).is_empty());
    assert_eq!(spec.artifacts().unwrap(), spec.artifacts().unwrap());
}
