//! Opt-in, tenant-scoped administration for explicitly registered JSON records.
//! Mount behind P10 authentication. Never derive Identity from client headers.
mod ui;
use axum::{
    Extension, Form, Json, Router,
    extract::{DefaultBodyLimit, FromRequest, Path, Query, Request, State},
    http::{StatusCode as Code, Uri, header},
    response::{IntoResponse, Redirect, Response},
    routing::{delete, get, patch, post},
};
use rustra_security::{
    audit::{Audit, Decision, Event},
    authorization::Identity,
};
use rustra_sqlx::{PgPool, sqlx};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

pub const SCHEMA: &str = include_str!("../schema.sql");
type Fields = BTreeMap<String, String>;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    List,
    Read,
    Create,
    Update,
    Delete,
}
use Operation::*;
impl Operation {
    fn label(self) -> &'static str {
        match self {
            List => "admin.list",
            Read => "admin.read",
            Create => "admin.create",
            Update => "admin.update",
            Delete => "admin.delete",
        }
    }
    fn writes(self) -> bool {
        matches!(self, Create | Update | Delete)
    }
}

pub struct Field {
    pub name: &'static str,
    pub read: &'static [&'static str],
    pub write: &'static [&'static str],
}
pub struct Resource {
    pub name: &'static str,
    pub operations: &'static [(Operation, &'static str)],
    pub fields: &'static [Field],
}
fn allows(user: &Identity, roles: &[&str]) -> bool {
    roles.iter().any(|r| user.roles.contains(*r))
}
fn identifier(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
}
impl Resource {
    fn validate(&self) -> bool {
        let mut names = BTreeSet::new();
        identifier(self.name)
            && self.name != "api"
            && (1..=32).contains(&self.fields.len())
            && self.fields.iter().all(|f| {
                identifier(f.name)
                    && f.name != "id"
                    && names.insert(f.name)
                    && f.read.iter().chain(f.write).all(|s| identifier(s))
            })
            && self.operations.iter().all(|(_, role)| identifier(role))
    }
    fn permits(&self, user: &Identity, op: Operation) -> bool {
        self.operations
            .iter()
            .any(|(operation, role)| *operation == op && user.roles.contains(*role))
    }
    fn readable(&self, user: &Identity, name: &str) -> bool {
        self.fields
            .iter()
            .any(|f| f.name == name && allows(user, f.read))
    }
    fn writable(&self, user: &Identity, name: &str) -> bool {
        self.fields
            .iter()
            .any(|f| f.name == name && allows(user, f.write))
    }
    fn project(&self, user: &Identity, (id, raw): (i64, String)) -> Result<Record, Code> {
        let mut fields: Fields =
            serde_json::from_str(&raw).map_err(|_| Code::INTERNAL_SERVER_ERROR)?;
        fields.retain(|name, _| self.readable(user, name));
        Ok(Record { id, fields })
    }
}
#[derive(Debug, thiserror::Error)]
#[error("invalid admin metadata or origin")]
pub struct Invalid;
#[derive(Default)]
pub struct Panel(Option<Arc<Config>>);
struct Config {
    pool: PgPool,
    origin: String,
    resources: BTreeMap<&'static str, Resource>,
    audit: Arc<dyn Audit>,
}
#[derive(Clone, Copy)]
struct Action {
    op: Operation,
    html: bool,
}
impl Panel {
    pub fn enable(
        pool: PgPool,
        origin: &str,
        resources: Vec<Resource>,
        audit: Arc<dyn Audit>,
    ) -> Result<Self, Invalid> {
        let uri = origin.parse::<Uri>().map_err(|_| Invalid)?;
        let scheme = uri.scheme_str().ok_or(Invalid)?;
        let host = uri.authority().ok_or(Invalid)?;
        if !matches!(scheme, "http" | "https")
            || host.as_str().contains('@')
            || origin != format!("{scheme}://{host}")
            || resources.is_empty()
        {
            return Err(Invalid);
        }
        let mut map = BTreeMap::new();
        for r in resources {
            if !r.validate() || map.insert(r.name, r).is_some() {
                return Err(Invalid);
            }
        }
        Ok(Self(Some(Arc::new(Config {
            pool,
            origin: origin.into(),
            resources: map,
            audit,
        }))))
    }
    pub fn router(self) -> Router {
        let Some(config) = self.0 else {
            return Router::new();
        };
        let api = |op| Extension(Action { op, html: false });
        let ui = |op| Extension(Action { op, html: true });
        Router::new()
            .route(
                "/admin/api/{resource}",
                get(dispatch)
                    .layer(api(List))
                    .merge(post(dispatch).layer(api(Create))),
            )
            .route(
                "/admin/api/{resource}/{id}",
                get(dispatch)
                    .layer(api(Read))
                    .merge(patch(dispatch).layer(api(Update)))
                    .merge(delete(dispatch).layer(api(Delete))),
            )
            .route(
                "/admin/{resource}",
                get(dispatch)
                    .layer(ui(List))
                    .merge(post(dispatch).layer(ui(Create))),
            )
            .route(
                "/admin/{resource}/{id}/update",
                post(dispatch).layer(ui(Update)),
            )
            .route(
                "/admin/{resource}/{id}/delete",
                post(dispatch).layer(ui(Delete)),
            )
            .layer(DefaultBodyLimit::max(32 * 1024))
            .with_state(config)
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
async fn dispatch(
    State(config): State<Arc<Config>>,
    Extension(action): Extension<Action>,
    Path(params): Path<Fields>,
    req: Request,
) -> Response {
    let result = config.process(action, params, req).await;
    let mut res = result.unwrap_or_else(IntoResponse::into_response);
    let status = res.status();
    let decision = match status {
        Code::UNAUTHORIZED => Decision::Unauthenticated,
        Code::FORBIDDEN => Decision::Forbidden,
        s if s.is_success() || s.is_redirection() => Decision::Allowed,
        s if s.is_server_error() => Decision::Unavailable,
        _ => Decision::Invalid,
    };
    config.audit.record(Event {
        timestamp: now(),
        decision,
        status: status.as_u16(),
        operation: Some(action.op.label()),
    });
    res.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    res.headers_mut().insert(header::CONTENT_SECURITY_POLICY,header::HeaderValue::from_static(
        "default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'; form-action 'self'; base-uri 'none'"));
    res.headers_mut().insert(
        header::REFERRER_POLICY,
        header::HeaderValue::from_static("no-referrer"),
    );
    res
}

#[derive(Serialize)]
struct Record {
    id: i64,
    fields: Fields,
}
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Page {
    limit: Option<u32>,
    offset: Option<u32>,
    field: Option<String>,
    value: Option<String>,
}
impl Page {
    fn limit(&self) -> u32 {
        self.limit.unwrap_or(20)
    }
    fn offset(&self) -> u32 {
        self.offset.unwrap_or(0)
    }
}

impl Config {
    async fn process(
        &self,
        action: Action,
        params: Fields,
        req: Request,
    ) -> Result<Response, Code> {
        let user = req
            .extensions()
            .get::<Identity>()
            .filter(|u| !u.subject.is_empty() && u.expires_at > now())
            .cloned()
            .ok_or(Code::UNAUTHORIZED)?;
        let tenant = user
            .tenant
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or(Code::FORBIDDEN)?;
        let r = self
            .resources
            .get(params["resource"].as_str())
            .ok_or(Code::NOT_FOUND)?;
        let op = action.op;
        if !r.permits(&user, op) {
            return Err(Code::FORBIDDEN);
        }
        if op.writes() {
            let mut origins = req.headers().get_all(header::ORIGIN).iter();
            if origins.next().and_then(|v| v.to_str().ok()) != Some(self.origin.as_str())
                || origins.next().is_some()
            {
                return Err(Code::FORBIDDEN);
            }
        }
        let id = || {
            params
                .get("id")
                .and_then(|v| v.parse::<i64>().ok())
                .filter(|n| *n > 0)
                .ok_or(Code::BAD_REQUEST)
        };
        if op == List {
            let Query(page) =
                Query::<Page>::try_from_uri(req.uri()).map_err(|_| Code::BAD_REQUEST)?;
            if !(1..=100).contains(&page.limit())
                || page.offset() > 1_000_000
                || page.field.is_some() != page.value.is_some()
                || page
                    .value
                    .as_ref()
                    .is_some_and(|s| s.len() > 1024 || s.contains('\0'))
            {
                return Err(Code::BAD_REQUEST);
            }
            if page
                .field
                .as_deref()
                .is_some_and(|name| !r.readable(&user, name))
            {
                return Err(Code::FORBIDDEN);
            }
            let rows: Vec<(i64, String)> = sqlx::query_as(
                "SELECT id,data::text FROM rustra_admin_records WHERE tenant=$1 AND resource=$2
                 AND ($3::text IS NULL OR data->>($3::text)=$4) ORDER BY id LIMIT $5 OFFSET $6",
            )
            .bind(tenant)
            .bind(r.name)
            .bind(&page.field)
            .bind(&page.value)
            .bind(i64::from(page.limit()) + 1)
            .bind(i64::from(page.offset()))
            .fetch_all(&self.pool)
            .await
            .map_err(unavailable)?;
            let more = rows.len() > page.limit() as usize;
            let records = rows
                .into_iter()
                .take(page.limit() as usize)
                .map(|row| r.project(&user, row))
                .collect::<Result<Vec<_>, _>>()?;
            if action.html {
                return Ok(ui::render(r, &user, &records, &page, more).into_response());
            }
            return Ok(Json(serde_json::json!({"items":records,"more":more})).into_response());
        }
        if op == Read {
            let row=sqlx::query_as("SELECT id,data::text FROM rustra_admin_records WHERE tenant=$1 AND resource=$2 AND id=$3")
                .bind(tenant).bind(r.name).bind(id()?).fetch_optional(&self.pool).await.map_err(unavailable)?.ok_or(Code::NOT_FOUND)?;
            return Ok(Json(r.project(&user, row)?).into_response());
        }
        let response = if op == Delete {
            let result = sqlx::query(
                "DELETE FROM rustra_admin_records WHERE tenant=$1 AND resource=$2 AND id=$3",
            )
            .bind(tenant)
            .bind(r.name)
            .bind(id()?)
            .execute(&self.pool)
            .await
            .map_err(unavailable)?;
            if result.rows_affected() == 0 {
                return Err(Code::NOT_FOUND);
            }
            Code::NO_CONTENT.into_response()
        } else {
            let fields = if action.html {
                Form::<Fields>::from_request(req, &())
                    .await
                    .map_err(|_| Code::BAD_REQUEST)?
                    .0
            } else {
                Json::<Fields>::from_request(req, &())
                    .await
                    .map_err(|_| Code::BAD_REQUEST)?
                    .0
            };
            if fields.is_empty() || fields.values().any(|s| s.len() > 1024 || s.contains('\0')) {
                return Err(Code::BAD_REQUEST);
            }
            if fields.keys().any(|k| !r.writable(&user, k)) {
                return Err(Code::FORBIDDEN);
            }
            let data = serde_json::to_string(&fields).map_err(|_| Code::BAD_REQUEST)?;
            if op == Create {
                let id:i64=sqlx::query_scalar("INSERT INTO rustra_admin_records(tenant,resource,data) VALUES($1,$2,$3::text::jsonb) RETURNING id")
                  .bind(tenant).bind(r.name).bind(data).fetch_one(&self.pool).await.map_err(unavailable)?;
                (Code::CREATED, Json(serde_json::json!({"id":id}))).into_response()
            } else {
                let result=sqlx::query("UPDATE rustra_admin_records SET data=data || $4::text::jsonb WHERE tenant=$1 AND resource=$2 AND id=$3")
                  .bind(tenant).bind(r.name).bind(id()?).bind(data).execute(&self.pool).await.map_err(unavailable)?;
                if result.rows_affected() == 0 {
                    return Err(Code::NOT_FOUND);
                }
                Code::NO_CONTENT.into_response()
            }
        };
        if action.html {
            Ok(Redirect::to(&format!("/admin/{}", r.name)).into_response())
        } else {
            Ok(response)
        }
    }
}
fn unavailable(_: sqlx::Error) -> Code {
    Code::SERVICE_UNAVAILABLE
}
