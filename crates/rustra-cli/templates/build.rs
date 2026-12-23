mod catalog;
use std::{
    env,
    fmt::Write,
    fs,
    path::{Path, PathBuf},
};

fn main() -> Result<(), String> {
    println!("cargo:rerun-if-changed=src/modules");
    println!("cargo:rerun-if-changed=rustra.json");
    println!("cargo:rerun-if-changed=migrations");
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let app = catalog::Catalog::load(root)?;
    let spec = app.spec()?;
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut code = String::from("pub mod modules {\n");
    let mut fields = String::new();
    for module in &app.modules {
        let name = &module.name;
        writeln!(code, "pub mod {name} {{").unwrap();
        for part in ["entity", "service", "repository", "controller", "resource"] {
            let file = root.join(format!("src/modules/{name}/{part}.rs"));
            if file.is_file() {
                writeln!(code, "#[path = {file:?}] pub mod {part};").unwrap();
                if part == "repository" && app.project.database.is_none() {
                    writeln!(fields, "pub {name}: modules::{name}::repository::Store,").unwrap();
                }
            }
        }
        code.push_str("}\n");
    }
    code.push_str("}\n");
    if app.project.database.is_some() {
        code.push_str("pub type AppState = sqlx::PgPool;\n");
    } else {
        writeln!(
            code,
            "#[derive(Clone,Default)] pub struct AppState {{ {fields} }}"
        )
        .unwrap();
    }
    code.push_str("pub fn application(state:AppState");
    if app.project.cache.is_some() {
        code.push_str(", cache:rustra::cache::Cache");
    }
    if app.project.auth.is_some() {
        code.push_str(", authority:rustra::security::oauth2::Authority)->Result<rustra::web::App,rustra::security::Error> {\n");
        code.push_str("use rustra::security::{Security,authorization::Policy};\nlet security = Security::new(authority)\n");
        for route in &app.routes {
            let ep = &route.endpoint;
            write!(code,".allow(rustra::web::http::Method::{},{:?},Policy::authenticated().scope(\"rustra.access\")",ep.method,ep.path).unwrap();
            for role in catalog::required_roles(&ep.method) {
                write!(code, ".role({role:?})").unwrap();
            }
            code.push_str(")?\n");
        }
        if app.project.openapi {
            code.push_str(".allow(rustra::web::http::Method::GET,\"/openapi.json\",Policy::authenticated().scope(\"rustra.access\").role(\"docs\"))?\n");
        }
        code.push_str(";\n");
    } else {
        code.push_str(")->rustra::web::App {\n");
    }
    code.push_str("let router = rustra::web::Router::<AppState>::new()\n");
    for route in &app.routes {
        let ep = &route.endpoint;
        let handler = ep.operation["operationId"].as_str().unwrap();
        writeln!(
            code,
            ".route({:?},rustra::web::routing::{}(modules::{}::{}::{handler}))",
            ep.path,
            ep.method.to_ascii_lowercase(),
            route.module,
            route.source
        )
        .unwrap();
    }
    if app.project.openapi {
        code.push_str(".route(\"/openapi.json\",rustra::web::routing::get(openapi))\n");
    }
    if app.project.cache.is_some() {
        code.push_str(".layer(axum::Extension(cache))\n");
    }
    code.push_str(".with_state(state);\n");
    if app.project.auth.is_some() {
        code.push_str("Ok(rustra::web::App::new().merge(security.protect(router,1048576)))\n}\n");
    } else {
        code.push_str("rustra::web::App::new().merge(router)\n}\n");
    }
    fs::write(out.join("openapi.json"), spec.to_string()).map_err(|e| e.to_string())?;
    fs::write(out.join("registry.rs"), code).map_err(|e| e.to_string())
}
