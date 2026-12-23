use crate::Contract;
use axum::{Json, Router, body::Bytes, http::header, response::Html, routing::get};
use std::path::Path;

/// Opt in to a local Swagger UI bundle. Serve this router only on an authorized interface.
pub fn documentation(spec: Contract, assets: impl AsRef<Path>) -> std::io::Result<Router> {
    let js = Bytes::from(std::fs::read(assets.as_ref().join("swagger-ui-bundle.js"))?);
    let css = Bytes::from(std::fs::read(assets.as_ref().join("swagger-ui.css"))?);
    let page = r##"<!doctype html><html lang="en"><meta charset="utf-8"><title>API reference</title>
<link rel="stylesheet" href="/docs/ui.css"><div id="api"></div>
<script src="/docs/ui.js"></script><script>
SwaggerUIBundle({url:"/openapi.json",dom_id:"#api",validatorUrl:null});
</script></html>"##;
    Ok(Router::new()
        .route("/openapi.json", get(move || async move { Json(spec.0) }))
        .route("/docs", get(move || async move { Html(page) }))
        .route(
            "/docs/ui.js",
            get(move || async move { ([(header::CONTENT_TYPE, "application/javascript")], js) }),
        )
        .route(
            "/docs/ui.css",
            get(move || async move { ([(header::CONTENT_TYPE, "text/css")], css) }),
        ))
}
