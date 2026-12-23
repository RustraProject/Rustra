use crate::{
    catalog::{self, Catalog, Endpoint, Project, Route, identifier},
    plan::Plan,
    project::crate_name,
    schema,
};
use clap::{Args, ValueEnum};
use serde_json::{Value, json};
use std::{fs, path::Path};

#[derive(Args)]
pub struct Generate {
    #[arg(value_enum)]
    kind: Kind,
    /// Lowercase Rust identifier.
    name: String,
    /// Read public table metadata via RUSTRA_TEST_DATABASE_URL (entity/resource).
    #[arg(long)]
    from_table: Option<String>,
    /// Show file contents without writing.
    #[arg(long, alias = "preview")]
    dry_run: bool,
}

#[derive(ValueEnum, Clone, Copy, PartialEq)]
enum Kind {
    Module,
    Controller,
    Service,
    Repository,
    Entity,
    Migration,
    Resource,
    Test,
}

pub fn module(plan: &mut Plan, name: &str, layer: &str, requires: &[&str]) {
    let data = json!({"name":name,"layer":layer,"requires":requires,"provides":[]});
    plan.add(
        format!("src/modules/{name}/module.json"),
        format!("{data:#}\n"),
    );
}

pub fn test(plan: &mut Plan, project: &Project, name: &str) -> Result<(), String> {
    if project.auth.is_some() {
        plan.add(
            format!("tests/{name}.rs"),
            include_str!("../templates/oidc_test.rs.txt").replace("@NAME@", name),
        );
        return Ok(());
    }
    let state = if project.database.is_some() {
        r#"sqlx::postgres::PgPoolOptions::new().connect_lazy("postgres://localhost/rustra_test").unwrap()"#
    } else {
        "AppState::default()"
    };
    plan.add(
        format!("tests/{name}.rs"),
        include_str!("../templates/test.rs.txt")
            .replace("@CRATE@", &crate_name(&project.name)?)
            .replace("@STATE@", state)
            .replace(
                "application(state)",
                if project.cache.is_some() {
                    r#"application(state, rustra::cache::Cache::local("test", 16).unwrap())"#
                } else {
                    "application(state)"
                },
            )
            .replace("@NAME@", name),
    );
    Ok(())
}

fn route(name: &str, source: &str, path: &str, method: &str, operation: Value) -> Route {
    Route {
        module: name.into(),
        source: source.into(),
        endpoint: Endpoint {
            method: method.into(),
            path: path.into(),
            operation,
        },
    }
}

fn register(plan: &mut Plan, routes: &[Route], code: String) {
    let first = &routes[0];
    let path = format!("src/modules/{}/{}", first.module, first.source);
    let meta = json!(routes.iter().map(|r| &r.endpoint).collect::<Vec<_>>());
    plan.add(format!("{path}.json"), format!("{meta:#}\n"));
    plan.add(format!("{path}.rs"), code);
}

pub fn database_readiness(plan: &mut Plan) {
    let endpoint = route(
        "ready",
        "controller",
        "/health/ready",
        "GET",
        json!({
            "operationId":"show_ready",
            "responses":{"200":{"description":"Database available"},"503":{"description":"Database unavailable"}}
        }),
    );
    register(plan,&[endpoint],r#"use axum::{Json, extract::State, http::StatusCode};

pub async fn show_ready(State(pool): State<crate::AppState>) -> Result<Json<serde_json::Value>, StatusCode> {
    sqlx::query("SELECT 1").execute(&pool).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    Ok(Json(serde_json::json!({"message":"ready"})))
}
"#.into());
}

pub fn controller(plan: &mut Plan, name: &str, path: &str, message: &str) -> Route {
    let id = format!("show_{name}");
    let ep = route(
        name,
        "controller",
        path,
        "GET",
        json!({"operationId":id,"responses":{"200":{"description":"OK","content":{"application/json":{"schema":{"type":"object","properties":{"message":{"type":"string"}}}}}}}}),
    );
    let code = format!(
        r#"pub async fn {id}() -> axum::Json<serde_json::Value> {{
    axum::Json(serde_json::json!({{"message":{message:?}}}))
}}
"#
    );
    register(plan, std::slice::from_ref(&ep), code);
    ep
}

fn migration(root: &Path, plan: &mut Plan, name: &str) -> Result<(), String> {
    let table = name.strip_prefix("create_").unwrap_or(name);
    if !identifier(table) || table.len() > 63 {
        return Err("Invalid migration table".into());
    }
    let mut existing = None;
    let mut latest = 0_i64;
    let dir = root.join("migrations");
    if dir.exists() {
        for file in fs::read_dir(dir).map_err(|e| e.to_string())? {
            let path = file
                .map_err(|e| e.to_string())?
                .file_name()
                .to_string_lossy()
                .to_string();
            if let Some((number, suffix)) = path.split_once('_')
                && let Ok(n) = number.parse::<i64>()
            {
                latest = latest.max(n);
                if suffix == format!("{name}.sql") {
                    existing = Some(path);
                }
            }
        }
    }
    let file = existing.unwrap_or_else(|| format!("{:04}_{name}.sql", latest.saturating_add(1)));
    plan.add(format!("migrations/{file}"),format!("CREATE TABLE \"{table}\" (\n    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,\n    name TEXT NOT NULL CHECK (char_length(name) BETWEEN 1 AND 120)\n);\n"));
    Ok(())
}

fn resource(plan: &mut Plan, name: &str, ty: &str, read_only: bool, cached: bool) -> Vec<Route> {
    let path = format!("/{name}s");
    let mut routes = vec![route(
        name,
        "resource",
        &path,
        "GET",
        json!({
            "operationId":format!("list_{name}"),"responses":{"200":{"description":"Up to 100 records","content":{"application/json":{"schema":{"type":"array","items":{"type":"object"}}}}}}
        }),
    )];
    let mut code = String::from(if cached && !read_only {
        include_str!("../templates/cached_list.rs.txt")
    } else {
        include_str!("../templates/resource.rs.txt")
    });
    if !read_only {
        plan.add(
            format!("src/modules/{name}/service.rs"),
            include_str!("../templates/service.rs"),
        );
        code.push('\n');
        code.push_str(&include_str!("../templates/create.rs.txt")
            .replace("@CACHE_ARG@",if cached {"Extension(cache):Extension<Cache>,"} else {""})
            .replace("@INVALIDATE@",if cached { "if cache.invalidate(LIST_KEY).await.is_err() { eprintln!(\"Cache invalidation pending after write\"); }\n    " } else {""}));
        routes.push(route(name,"resource",&path,"POST",json!({
            "operationId":format!("create_{name}"),
            "requestBody":{"required":true,"content":{"application/json":{"example":{"name":"Sample"},"schema":{"type":"object","properties":{"name":{"type":"string","maxLength":120}},"required":["name"]}}}},
            "responses":{"201":{"description":"Created"},"422":{"description":"Invalid name"}}
        })));
    }
    register(
        plan,
        &routes,
        code.replace("@TYPE@", ty).replace("@NAME@", name),
    );
    routes
}

pub fn generate(root: &Path, options: Generate) -> Result<Value, String> {
    let name = options.name.as_str();
    if !identifier(name) || name.len() > 56 || name.ends_with('_') || name.contains("__") {
        return Err("Use a lowercase snake_case Rust identifier up to 56 characters".into());
    }
    let mut app = Catalog::load(root)?;
    app.spec()?;
    let pg = app.project.database.as_deref() == Some("postgres");
    let kind = options.kind;
    if options.from_table.is_some() && (!pg || !matches!(kind, Kind::Resource | Kind::Entity)) {
        return Err("--from-table requires a PostgreSQL entity or resource".into());
    }
    let mut plan = Plan::default();
    let dir = format!("src/modules/{name}");
    if !matches!(kind, Kind::Migration | Kind::Test) && !app.modules.iter().any(|m| m.name == name)
    {
        module(&mut plan, name, "feature", &[]);
    }
    let mut routes = Vec::new();
    match kind {
        Kind::Module => (),
        Kind::Test => test(&mut plan, &app.project, name)?,
        Kind::Migration => migration(root, &mut plan, name)?,
        Kind::Controller => routes.push(controller(&mut plan, name, &format!("/{name}"), name)),
        Kind::Service => plan.add(
            format!("{dir}/service.rs"),
            include_str!("../templates/service.rs"),
        ),
        Kind::Entity | Kind::Repository | Kind::Resource => {
            let ty = name
                .split('_')
                .map(|s| s[..1].to_uppercase() + &s[1..])
                .collect::<String>();
            if matches!(
                ty.as_str(),
                "Self"
                    | "String"
                    | "Option"
                    | "Result"
                    | "Vec"
                    | "Arc"
                    | "Mutex"
                    | "Store"
                    | "AppState"
                    | "State"
                    | "Input"
                    | "Json"
                    | "StatusCode"
            ) {
                return Err(format!("Entity type {ty} conflicts with a generated name"));
            }
            let model = if let Some(table) = &options.from_table {
                schema::inspect(table, &ty)?
            } else {
                let (derives, key, repo) = if pg {
                    (
                        format!(
                            "#[derive(Clone, serde::Serialize, sqlx::FromRow, rustra::Entity)]\n#[entity(table = \"{name}s\")]"
                        ),
                        "#[column(key, generated)]\n    ",
                        include_str!("../templates/postgres.rs.txt"),
                    )
                } else {
                    (
                        "#[derive(Clone, serde::Serialize)]".into(),
                        "",
                        include_str!("../templates/store.rs.txt"),
                    )
                };
                let derives = if app.project.cache.is_some() {
                    derives.replace("serde::Serialize", "serde::Serialize, serde::Deserialize")
                } else {
                    derives
                };
                schema::Model {
                    entity: format!(
                        "{derives}\npub struct {ty} {{\n    {key}pub id: i64,\n    pub name: String,\n}}\n"
                    ),
                    repository: repo.replace("@NAME@", name).replace("@TYPE@", &ty),
                }
            };
            plan.add(format!("{dir}/entity.rs"), model.entity);
            if kind != Kind::Entity {
                plan.add(format!("{dir}/repository.rs"), model.repository);
            }
            if kind == Kind::Resource {
                if pg && options.from_table.is_none() {
                    migration(root, &mut plan, &format!("create_{name}s"))?;
                }
                routes = resource(
                    &mut plan,
                    name,
                    &ty,
                    options.from_table.is_some(),
                    app.project.cache.is_some(),
                );
            }
        }
    }
    if let Some(first) = routes.first() {
        app.routes
            .retain(|r| r.module != first.module || r.source != first.source);
        app.routes.extend(routes);
        let errors = catalog::route_errors(&app.routes, app.project.openapi);
        if !errors.is_empty() {
            return Err(errors.join("\n"));
        }
    }
    plan.apply(root, options.dry_run)
}
