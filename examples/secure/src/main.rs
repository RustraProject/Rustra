//! Loopback-only Keycloak contract exercised by tools/security.py.
use axum::{Extension, Json, extract::State, http::Method, routing::get};
use rustra::{
    openapi::Api,
    security::{
        Security,
        audit::{Audit, Event},
        authorization::{Identity, Policy, schemes},
        cors::Origins,
        oauth2::Authority,
        oidc::Browser,
        rate_limit::Limits,
    },
    web::App,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

struct TestAudit;
impl Audit for TestAudit {
    fn record(&self, event: Event) {
        eprintln!("{}", json!(event));
    }
}

type Records = Arc<Mutex<HashMap<String, Vec<String>>>>;
const RECORDS: &str = "/tenants/{tenant}/records";
async fn records(Extension(user): Extension<Identity>, State(db): State<Records>) -> Json<Value> {
    let rows = db.lock().unwrap();
    Json(json!(
        rows.get(user.tenant.as_ref().unwrap())
            .cloned()
            .unwrap_or_default()
    ))
}
async fn create(
    Extension(user): Extension<Identity>,
    State(db): State<Records>,
    Json(body): Json<Value>,
) -> (axum::http::StatusCode, Json<Value>) {
    let Some(value) = body["name"].as_str().filter(|s| !s.trim().is_empty()) else {
        return (
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({})),
        );
    };
    db.lock()
        .unwrap()
        .entry(user.tenant.unwrap())
        .or_default()
        .push(value.to_owned());
    (axum::http::StatusCode::CREATED, Json(json!({"name":value})))
}

fn metadata(id: &str, status: &str) -> Value {
    json!({"operationId":id,"parameters":[{"in":"path","name":"tenant","required":true,"schema":{"type":"string"}}],
           "responses":{(status):{"description":"OK"}}})
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let origin = format!("http://{}", listener.local_addr()?);
    let provider =
        Authority::for_loopback_test(&std::env::var("RUSTRA_TEST_ISSUER")?, "rustra-api").await?;
    let browser = Browser::for_loopback_test(
        "browser".into(),
        std::env::var("RUSTRA_TEST_CLIENT_SECRET")?,
        format!("{origin}/auth/callback"),
    )?
    .scope("records");
    let read = Policy::authenticated().tenant("tenant").scope("records");
    let write = read.clone().role("writer").once();
    let mut post = metadata("create_record", "201");
    post["requestBody"] = json!({"required":true,"content":{"application/json":{"schema":{"type":"object","required":["name"],"properties":{"name":{"type":"string"}}}}}});
    let (router, contract) = Api::<Records>::new(
        "Private records",
        "1",
        json!({"securitySchemes":schemes(true)}),
    )
    .operation(
        Method::GET,
        RECORDS,
        records,
        read.describe(metadata("list_records", "200"), true),
    )?
    .operation(Method::POST, RECORDS, create, write.describe(post, true))?
    .finish(Records::default())?;
    let router = router
        .route(
            "/openapi.json",
            get(move || async move { Json(contract.value().clone()) }),
        )
        .route("/manage", get(|| async { "private" }))
        .route("/profile/{subject}", get(|| async { "profile" }));
    let limit = std::env::var("RUSTRA_TEST_LIMIT")
        .unwrap_or("120".into())
        .parse()?;
    let security = Security::new(provider)
        .browser(browser)
        .audit(Arc::new(TestAudit))
        .origins(
            Origins::default()
                .allow(&origin)?
                .allow("https://ui.example")?,
        )
        .limits(Limits::new(limit, Duration::from_secs(60))?)
        .allow(Method::GET, RECORDS, read)?
        .allow(Method::POST, RECORDS, write)?
        .allow(
            Method::GET,
            "/profile/{subject}",
            Policy::authenticated().owner("subject"),
        )?
        .allow(
            Method::GET,
            "/openapi.json",
            Policy::authenticated().role("writer"),
        )?;
    let app = App::new().merge(security.protect(router, 8192));
    println!("Listening on {}", listener.local_addr()?);
    app.serve_on(listener, async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await?;
    Ok(())
}
