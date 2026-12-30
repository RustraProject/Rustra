//! Shared persistence, access policy and wire contract. No framework-specific setup.
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request},
    http::{Method, StatusCode as Code, header::AUTHORIZATION},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::env;
use subtle::ConstantTimeEq;

pub mod schema;
pub use sqlx::PgPool;
pub type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

pub fn valid_name(s: &str) -> bool {
    !s.trim().is_empty() && s.chars().count() <= 100
}
pub fn valid_email(s: &str) -> bool {
    s.len() <= 254
        && s.is_ascii()
        && !s.contains(char::is_whitespace)
        && s.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty()
                && !domain.contains('@')
                && domain.contains('.')
                && domain.split('.').all(|label| !label.is_empty())
        })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub name: String,
    pub email: String,
}
#[derive(Serialize, sqlx::FromRow)]
pub struct User {
    pub id: i64,
    pub name: String,
}

pub async fn insert(pool: &PgPool, input: Input) -> std::result::Result<User, Code> {
    sqlx::query_as("INSERT INTO directory_users(name,email) VALUES ($1,$2) RETURNING id,name")
        .bind(input.name.trim())
        .bind(input.email.to_ascii_lowercase())
        .fetch_one(pool)
        .await
        .map_err(|e| {
            if e.as_database_error()
                .is_some_and(|e| e.is_unique_violation())
            {
                Code::CONFLICT
            } else {
                Code::INTERNAL_SERVER_ERROR
            }
        })
}
pub async fn find(pool: &PgPool, id: i64) -> std::result::Result<Json<User>, Code> {
    sqlx::query_as("SELECT id,name FROM directory_users WHERE id=$1")
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(|_| Code::INTERNAL_SERVER_ERROR)?
        .map(Json)
        .ok_or(Code::NOT_FOUND)
}
pub async fn page(
    pool: &PgPool,
    start: usize,
    size: usize,
) -> std::result::Result<Json<Vec<User>>, Code> {
    sqlx::query_as("SELECT id,name FROM directory_users ORDER BY id LIMIT $1 OFFSET $2")
        .bind(size as i64)
        .bind(start as i64)
        .fetch_all(pool)
        .await
        .map(Json)
        .map_err(|_| Code::INTERNAL_SERVER_ERROR)
}

#[derive(Clone)]
struct Credentials {
    reader: String,
    writer: String,
}
impl Credentials {
    fn load() -> Result<Self> {
        let load = |name: &str| -> Result<String> {
            let v = env::var(name)?;
            if v.len() != 64 || !v.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err(format!("{name} needs 64 hexadecimal characters").into());
            }
            Ok(format!("Bearer {v}"))
        };
        let keys = Self {
            reader: load("DIRECTORY_READER")?,
            writer: load("DIRECTORY_WRITER")?,
        };
        if keys.reader == keys.writer {
            return Err("Reader and writer keys must differ".into());
        }
        Ok(keys)
    }
    async fn authorize(&self, req: Request, next: Next) -> Response {
        let mut values = req.headers().get_all(AUTHORIZATION).iter();
        let credential = values.next().map(|v| v.as_bytes()).unwrap_or_default();
        let writer = bool::from(credential.ct_eq(self.writer.as_bytes()));
        let reader = bool::from(credential.ct_eq(self.reader.as_bytes()));
        if values.next().is_some() || !(writer || reader) {
            return (Code::UNAUTHORIZED, [("www-authenticate", "Bearer")]).into_response();
        }
        if req.method() != Method::GET && req.method() != Method::HEAD && !writer {
            return Code::FORBIDDEN.into_response();
        }
        next.run(req).await
    }
}

pub fn protect(router: Router) -> Result<Router> {
    let keys = Credentials::load()?;
    Ok(router
        .layer(DefaultBodyLimit::max(4096))
        .layer(middleware::from_fn(move |req, next| {
            let keys = keys.clone();
            async move { keys.authorize(req, next).await }
        })))
}
pub async fn contract() -> Json<Value> {
    Json(schema::spec())
}
pub async fn listen() -> Result<tokio::net::TcpListener> {
    let port = env::var("PORT")
        .unwrap_or_else(|_| "8080".into())
        .parse::<u16>()?;
    let tcp = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    println!("Listening on {}", tcp.local_addr()?);
    Ok(tcp)
}
pub async fn connect() -> Result<Option<PgPool>> {
    let cmd = env::args().nth(1).unwrap_or_else(|| "serve".into());
    match cmd.as_str() {
        "export" => {
            println!("{}", serde_json::to_string_pretty(&schema::spec())?);
            return Ok(None);
        }
        "migrate" | "serve" => {}
        _ => return Err("Expected migrate, export or serve".into()),
    }
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(8)
        .connect(&env::var("DATABASE_URL")?)
        .await?;
    if cmd == "migrate" {
        sqlx::migrate!("./migrations").run(&pool).await?;
        pool.close().await;
        return Ok(None);
    }
    sqlx::query("SELECT id FROM directory_users LIMIT 0")
        .execute(&pool)
        .await?;
    Ok(Some(pool))
}
pub async fn errors(req: Request, next: Next) -> Response {
    let response = next.run(req).await;
    let code = response.status();
    if code.is_client_error() || code.is_server_error() {
        let mut out = (
            code,
            Json(json!({"error":code.canonical_reason().unwrap_or("Request failed")})),
        )
            .into_response();
        if code == Code::UNAUTHORIZED {
            out.headers_mut().insert(
                "www-authenticate",
                "Bearer".parse().expect("static challenge"),
            );
        }
        return out;
    }
    response
}

#[cfg(test)]
mod tests {
    #[test]
    fn validate_directory_fields() {
        for value in [
            "invalid",
            "@host.test",
            "a@b..test",
            "a@b@c.test",
            "a @b.test",
        ] {
            assert!(!super::valid_email(value));
        }
        assert!(super::valid_email("reader@example.test"));
        assert!(!super::valid_name("  "));
        assert!(super::valid_name("سارا"));
    }
}
