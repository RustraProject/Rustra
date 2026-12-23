use axum::{
    Router,
    body::{Body, to_bytes},
    http::StatusCode,
    routing::post,
};
use rustra::{
    error::protect,
    prelude::*,
    validation::{HeaderMap, Multipart, Upload, Violation},
};
use rustra_test::{TestApp, request};
use serde::Deserialize;

#[derive(Validate)]
struct Contact {
    #[validate(non_empty)]
    name: String,
}

#[derive(Validate)]
#[validate(check=interval)]
struct Data {
    #[validate(nested)]
    contact: Contact,
    #[validate(min = 1)]
    start: u16,
    end: u16,
}
fn interval(value: &Data) -> Vec<Violation> {
    if value.start > value.end {
        vec![Violation {
            field: "end".into(),
            code: "before_start",
        }]
    } else {
        vec![]
    }
}
#[test]
fn nested_and_cross_field_validation() {
    let issues = Data {
        contact: Contact { name: "".into() },
        start: 3,
        end: 2,
    }
    .violations();
    assert_eq!(issues.len(), 2);
    assert_eq!(issues[0].field, "contact.name");
    assert_eq!(issues[1].code, "before_start");
    assert!(
        Data {
            contact: Contact { name: "ok".into() },
            start: 0,
            end: 1
        }
        .validate()
        .is_err()
    );
}

#[derive(Deserialize)]
struct Message {
    text: String,
}

#[tokio::test]
async fn form_multipart_headers_and_streams() {
    let form = post(|headers: HeaderMap, Form(data): Form<Message>| async move {
        format!("{}:{}", headers["x-id"].to_str().unwrap(), data.text)
    });
    let multipart = post(|mut input: Multipart| async move {
        let field = input.next_field().await.unwrap().unwrap();
        field.text().await.unwrap()
    });
    let stream = post(|Upload(body): Upload| async move {
        let data = to_bytes(body, 256)
            .await
            .map_err(|_| StatusCode::PAYLOAD_TOO_LARGE)?;
        Ok::<_, StatusCode>(data)
    });
    let app = TestApp::new(protect(
        Router::new()
            .route("/form", form)
            .route("/multipart", multipart)
            .route("/stream", stream)
            .route("/empty", post(|| async { NoContent })),
        256,
    ));
    for (path, media, data, expected) in [
        (
            "/form",
            "application/x-www-form-urlencoded",
            "text=hi+there",
            "1:hi there",
        ),
        (
            "/multipart",
            "multipart/form-data; boundary=rustra",
            "--rustra\r\nContent-Disposition: form-data; name=\"text\"\r\n\r\nhello\r\n--rustra--\r\n",
            "hello",
        ),
        ("/stream", "application/octet-stream", "bytes", "bytes"),
    ] {
        let reply = app
            .send(
                request("POST", path)
                    .header("content-type", media)
                    .header("x-id", "1")
                    .body(Body::from(data))
                    .unwrap(),
            )
            .await;
        reply.assert_status(200).assert_body(expected);
    }
    app.send(request("POST", "/stream").body(Body::empty()).unwrap())
        .await
        .assert_status(415);
    app.send(request("POST", "/empty").body(Body::empty()).unwrap())
        .await
        .assert_status(204)
        .assert_body("");
}
