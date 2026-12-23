use framework::prelude::*;

fn main() {
    let _router = App::new()
        .route("/health", get(|| async { "ok" }))
        .into_router();
}
