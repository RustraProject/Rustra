use rustra::prelude::*;

pub fn app() -> App {
    App::new()
        .route("/hello", get(|| async { "Hello, Rustra!" }))
        .route("/health/live", get(|| async { "ok" }))
}
