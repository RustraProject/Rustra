//! Explicit and generated routing through a renamed dependency.
//!
//! Non-async handlers are rejected.
//! ```compile_fail
//! use kit::prelude::*;
//! #[controller("/bad")]
//! struct Bad;
//! #[routes]
//! impl Bad { #[get("/")] fn index(&self) {} }
//! ```
//!
//! The path binding must match its template.
//! ```compile_fail
//! use kit::prelude::*;
//! #[controller("/bad")]
//! struct Bad;
//! #[routes]
//! impl Bad { #[get("/{id}")] async fn show(&self,Path(other):Path<i64>) {} }
//! ```
pub mod heartbeat;
use kit::prelude::*;
use kit::web::{RouteError, http::Method};
use std::sync::Arc;

#[service]
pub struct Messages<T> {
    prefix: T,
}

#[controller("/users")]
#[derive(Inject)]
pub struct Users {
    messages: Arc<Messages<String>>,
}

#[routes]
impl Users {
    #[get("/{id}")]
    pub async fn show(&self, Path(id): Path<u64>) -> String {
        format!("{} {id}", self.messages.prefix)
    }

    #[post("/")]
    pub async fn create(&self) -> &'static str {
        "created"
    }
}

#[derive(Configuration, serde::Deserialize)]
#[config(prefix = "messages")]
pub struct Options {
    pub prefix: String,
}

pub fn routes(prefix: String) -> Result<Routes, RouteError> {
    Users::inject(Arc::new(Messages::inject(prefix))).routes()
}

pub fn explicit(prefix: String) -> Result<Routes, RouteError> {
    Routes::new()
        .at(
            Method::GET,
            "/users/{id}",
            move |Path(id): Path<u64>| async move { format!("{prefix} {id}") },
        )?
        .at(Method::POST, "/users/", || async { "created" })
}

pub fn app() -> Result<App, RouteError> {
    Ok(routes("User".into())?.into_app())
}
