use super::Result;
use axum::body::Body;
use rustra::{
    admin::{Field, Operation::*, Panel, Resource},
    postgres::Database,
    security::{
        audit::{Decision, Journal},
        authorization::Identity,
    },
};
use rustra_test::{Response, TestApp, request};
use std::sync::Arc;
const ORIGIN: &str = "https://admin.example.test";
const API: &str = "/admin/api/reports";
const UI: &str = "/admin/reports";
const NEW: &str = r#"{"title":"<script>alert(1)</script>","private_note":"sensitive content"}"#;

fn metadata() -> Resource {
    Resource {
        name: "reports",
        fields: &[
            Field {
                name: "title",
                read: &["reader", "owner"],
                write: &["owner", "editor"],
            },
            Field {
                name: "private_note",
                read: &["owner"],
                write: &["owner"],
            },
        ],
        operations: &[
            (Create, "owner"),
            (List, "owner"),
            (Read, "owner"),
            (Delete, "owner"),
            (Update, "owner"),
            (List, "reader"),
            (Read, "reader"),
            (Update, "editor"),
        ],
    }
}
async fn send(app: &TestApp, role: &str, method: &str, url: &str, body: &str) -> Response {
    let origin = if role == "cross" {
        "https://untrusted.example.test"
    } else {
        ORIGIN
    };
    let mime = if url.starts_with(API) {
        "application/json"
    } else {
        "application/x-www-form-urlencoded"
    };
    let mut req = request(method, url)
        .header("Content-Type", mime)
        .header("Origin", origin)
        .body(Body::from(body.to_owned()))
        .unwrap();
    if !role.is_empty() {
        let tenant = if role == "other" {
            "tenant-b"
        } else {
            "tenant-a"
        };
        let roles = match role {
            "other" | "cross" | "expired" => "owner",
            "editor" => "editor reader",
            s => s,
        };
        req.extensions_mut().insert(Identity {
            subject: "test-user".into(),
            tenant: Some(tenant.into()),
            roles: roles.split_whitespace().map(str::to_owned).collect(),
            scopes: Default::default(),
            expires_at: if role == "expired" { 0 } else { u64::MAX },
        });
    }
    app.send(req).await
}
fn hidden(r: &Response) {
    let text = std::str::from_utf8(&r.body).unwrap();
    assert!(!text.contains("private_note") && !text.contains("sensitive content"));
}
pub async fn check(db: &Database) -> Result {
    let disabled = TestApp::new(Panel::default().router());
    for path in [API, UI] {
        send(&disabled, "owner", "GET", path, "")
            .await
            .assert_status(404);
    }
    let journal = Arc::new(Journal::default());
    let panel = Panel::enable(db.pool().clone(), ORIGIN, vec![metadata()], journal.clone())?;
    let app = TestApp::new(panel.router());
    for role in ["", "expired"] {
        send(&app, role, "GET", UI, "").await.assert_status(401);
    }
    send(&app, "stranger", "GET", API, "")
        .await
        .assert_status(403);
    send(&app, "owner", "GET", "/admin/api/unknown", "")
        .await
        .assert_status(404);
    send(&app, "cross", "POST", API, NEW)
        .await
        .assert_status(403);
    send(&app, "reader", "POST", API, NEW)
        .await
        .assert_status(403);
    let id = send(&app, "owner", "POST", API, NEW)
        .await
        .assert_status(201)
        .json()["id"]
        .as_i64()
        .unwrap();
    let item = format!("{API}/{id}");
    let ui_item = format!("{UI}/{id}");
    send(&app, "other", "GET", &item, "")
        .await
        .assert_status(404);
    send(&app, "other", "DELETE", &item, "")
        .await
        .assert_status(404);
    send(&app, "reader", "DELETE", &item, "")
        .await
        .assert_status(403);
    send(&app, "editor", "PATCH", &item, NEW)
        .await
        .assert_status(403);
    send(
        &app,
        "editor",
        "POST",
        &format!("{ui_item}/update"),
        "private_note=changed",
    )
    .await
    .assert_status(403);
    send(&app, "owner", "PATCH", &item, r#"{"unknown":"field"}"#)
        .await
        .assert_status(403);
    send(
        &app,
        "reader",
        "GET",
        &format!("{API}?field=private_note&value=guess"),
        "",
    )
    .await
    .assert_status(403);
    send(&app, "reader", "GET", &format!("{API}?limit=101"), "")
        .await
        .assert_status(400);
    for path in [UI, API, &item] {
        let res = send(&app, "reader", "GET", path, "").await;
        hidden(
            res.assert_status(200)
                .assert_header("cache-control", "no-store"),
        );
        if path == UI {
            let html = std::str::from_utf8(&res.body)?;
            assert!(
                html.contains("&lt;script&gt;")
                    && !html.contains("<script>")
                    && !html.contains("Delete")
            );
        }
    }
    send(&app, "editor", "PATCH", &item, r#"{"title":"updated"}"#)
        .await
        .assert_status(204);
    let owner = send(&app, "owner", "GET", &item, "")
        .await
        .assert_status(200)
        .json();
    assert_eq!(owner["fields"]["private_note"], "sensitive content");
    assert_eq!(owner["fields"]["title"], "updated");
    send(&app, "owner", "POST", UI, "title=second")
        .await
        .assert_status(303);
    let list = send(&app, "reader", "GET", &format!("{API}?limit=1"), "")
        .await
        .assert_status(200)
        .json();
    assert_eq!(list["more"], true);
    let second = send(
        &app,
        "reader",
        "GET",
        &format!("{API}?limit=1&offset=1"),
        "",
    )
    .await
    .assert_status(200)
    .json();
    assert_eq!(second["items"][0]["fields"]["title"], "second");
    let filter = send(
        &app,
        "reader",
        "GET",
        &format!("{API}?field=title&value=second"),
        "",
    )
    .await
    .assert_status(200)
    .json();
    assert_eq!(filter, second);
    send(
        &app,
        "owner",
        "POST",
        &format!("{ui_item}/update"),
        "title=edited",
    )
    .await
    .assert_status(303);
    assert_eq!(
        send(&app, "reader", "GET", &item, "").await.json()["fields"]["title"],
        "edited"
    );
    send(&app, "owner", "POST", &format!("{ui_item}/delete"), "")
        .await
        .assert_status(303);
    send(&app, "owner", "GET", &item, "")
        .await
        .assert_status(404);
    let id2 = second["items"][0]["id"].as_i64().unwrap();
    send(&app, "owner", "DELETE", &format!("{API}/{id2}"), "")
        .await
        .assert_status(204);
    let audit = journal.snapshot();
    assert!(
        audit
            .iter()
            .any(|e| e.operation == Some("admin.delete") && e.decision == Decision::Forbidden)
    );
    assert!(
        audit
            .iter()
            .any(|e| e.operation == Some("admin.update") && e.decision == Decision::Allowed)
    );
    let payload = serde_json::to_string(&audit)?;
    assert!(!payload.contains("private_note") && !payload.contains("sensitive content"));
    println!(
        "admin {} audited requests, default off, operations, origin, tenant, projection, UI and API CRUD passed",
        audit.len()
    );
    Ok(())
}
