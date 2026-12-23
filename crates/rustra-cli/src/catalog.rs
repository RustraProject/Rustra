//! Project format shared by the CLI and the generated build script.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

#[derive(Deserialize, Serialize)]
pub struct Project {
    pub name: String,
    pub template: String,
    pub database: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache: Option<String>,
    pub openapi: bool,
    pub docker: bool,
    pub required_env: Vec<String>,
}

#[derive(Deserialize, Serialize)]
pub struct Module {
    pub name: String,
    pub layer: String,
    #[serde(default)]
    pub requires: Vec<String>,
    #[serde(default)]
    pub provides: Vec<String>,
}

#[derive(Deserialize, Serialize)]
pub struct Endpoint {
    pub method: String,
    pub path: String,
    pub operation: Value,
}

#[derive(Serialize)]
pub struct Route {
    pub module: String,
    pub source: String,
    #[serde(flatten)]
    pub endpoint: Endpoint,
}

pub struct Catalog {
    pub project: Project,
    pub modules: Vec<Module>,
    pub routes: Vec<Route>,
    pub errors: Vec<String>,
}

pub fn read<T: serde::de::DeserializeOwned>(file: &Path) -> Result<T, String> {
    let bytes = fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", file.display()))
}

pub fn identifier(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
        && syn::parse_str::<syn::Ident>(name).is_ok()
        && name != "gen"
}

impl Catalog {
    pub fn load(root: &Path) -> Result<Self, String> {
        let project = read(&root.join("rustra.json"))?;
        let mut catalog = Self {
            project,
            modules: vec![],
            routes: vec![],
            errors: vec![],
        };
        let dirs =
            fs::read_dir(root.join("src/modules")).map_err(|e| format!("src/modules: {e}"))?;
        let mut entries = dirs
            .map(|e| e.map(|d| d.path()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        entries.sort();
        for dir in entries {
            if !dir.is_dir() {
                continue;
            }
            if dir.is_symlink() {
                return Err(format!("Linked module {}", dir.display()));
            }
            let module: Module = read(&dir.join("module.json"))?;
            if !identifier(&module.name) || dir.file_name().unwrap() != module.name.as_str() {
                catalog.errors.push(format!(
                    "Invalid or mismatched module name {} in {}",
                    module.name,
                    dir.display()
                ));
            }
            for source in ["controller", "resource"] {
                let meta = dir.join(format!("{source}.json"));
                let code = dir.join(format!("{source}.rs"));
                if meta.is_file() != code.is_file() {
                    catalog
                        .errors
                        .push(format!("Incomplete registration {}::{source}", module.name));
                }
                if meta.is_file() {
                    let endpoints: Vec<Endpoint> = read(&meta)?;
                    catalog
                        .routes
                        .extend(endpoints.into_iter().map(|endpoint| Route {
                            module: module.name.clone(),
                            source: source.into(),
                            endpoint,
                        }));
                }
            }
            catalog.modules.push(module);
        }
        catalog.validate();
        Ok(catalog)
    }

    fn validate(&mut self) {
        if !matches!(self.project.database.as_deref(), None | Some("postgres")) {
            self.errors.push("Unsupported database preset".into());
        }
        if !matches!(
            self.project.template.as_str(),
            "minimal" | "enterprise" | "modular"
        ) {
            self.errors.push("Unsupported project template".into());
        }
        if !matches!(self.project.cache.as_deref(), None | Some("redis")) {
            self.errors.push("Unsupported cache preset".into());
        }
        if !matches!(self.project.auth.as_deref(), None | Some("oidc")) {
            self.errors.push("Unsupported authentication preset".into());
        }
        let mut graph = BTreeMap::new();
        let mut providers = BTreeMap::new();
        for m in &self.modules {
            if graph.insert(m.name.as_str(), m).is_some() {
                self.errors.push(format!("Duplicate module {}", m.name));
            }
            if !matches!(m.layer.as_str(), "domain" | "feature" | "adapter") {
                self.errors.push(format!("Unknown layer {}", m.layer));
            }
            for key in &m.provides {
                if let Some(other) = providers.insert(key, &m.name) {
                    self.errors.push(format!(
                        "Conflicting provider {key} in {other} and {}",
                        m.name
                    ));
                }
            }
        }
        let mut pending = BTreeMap::new();
        for m in &self.modules {
            let mut edges = BTreeSet::new();
            for name in &m.requires {
                if let Some(dep) = graph.get(name.as_str()) {
                    edges.insert(name.as_str());
                    if (m.layer == "domain" && dep.layer != "domain")
                        || (m.layer == "feature" && dep.layer == "adapter")
                    {
                        self.errors
                            .push(format!("Layer violation {} -> {name}", m.name));
                    }
                } else {
                    self.errors
                        .push(format!("Missing dependency {} -> {name}", m.name));
                }
            }
            pending.insert(m.name.as_str(), edges);
        }
        while let Some((&leaf, _)) = pending.iter().find(|(_, edges)| edges.is_empty()) {
            pending.remove(leaf);
            for edges in pending.values_mut() {
                edges.remove(leaf);
            }
        }
        if !pending.is_empty() {
            self.errors
                .push(format!("Dependency cycle blocks {:?}", pending.keys()));
        }
        self.errors
            .extend(route_errors(&self.routes, self.project.openapi));
    }

    pub fn spec(&self) -> Result<Value, String> {
        if !self.errors.is_empty() {
            return Err(self.errors.join("\n"));
        }
        let mut spec = json!({"openapi":"3.0.3","info":{"title":self.project.name,"version":"0.1.0"},"paths":{}});
        if self.project.auth.is_some() {
            spec["components"]["securitySchemes"]["bearerAuth"] =
                json!({"type":"http","scheme":"bearer","bearerFormat":"JWT"});
            spec["security"] = json!([{"bearerAuth":[]}]);
        }
        for route in &self.routes {
            let ep = &route.endpoint;
            let mut op = ep.operation.clone();
            if self.project.auth.is_some() {
                op["security"] = json!([{"bearerAuth":[]}]);
                op["x-rustra-policy"] =
                    json!({"scopes":["rustra.access"],"roles":required_roles(&ep.method)});
                for (status, message) in [
                    ("401", "Authentication required"),
                    ("403", "Forbidden"),
                    ("429", "Rate limited"),
                ] {
                    op["responses"][status] = json!({"description":message});
                }
            }
            spec["paths"][&ep.path][ep.method.to_ascii_lowercase()] = op;
        }
        Ok(spec)
    }
}

pub fn required_roles(method: &str) -> &'static [&'static str] {
    if method == "GET" { &[] } else { &["writer"] }
}

pub fn route_errors(routes: &[Route], openapi: bool) -> Vec<String> {
    let mut errors = vec![];
    let mut ids = BTreeSet::new();
    let mut methods = BTreeMap::<&str, matchit::Router<()>>::new();
    let mut paths = matchit::Router::<()>::new();
    let mut registered = BTreeSet::new();
    if openapi {
        methods
            .entry("GET")
            .or_default()
            .insert("/openapi.json", ())
            .unwrap();
    }
    for route in routes {
        let ep = &route.endpoint;
        if registered.insert(&ep.path) && paths.insert(ep.path.clone(), ()).is_err() {
            errors.push(format!("Conflicting route pattern {}", ep.path));
        }
        let id = ep.operation["operationId"].as_str().unwrap_or_default();
        if !identifier(id) || !ids.insert(id) {
            errors.push(format!("Invalid or duplicate operationId {id}"));
        }
        if !matches!(
            ep.method.as_str(),
            "GET" | "POST" | "PUT" | "PATCH" | "DELETE"
        ) || !ep.path.starts_with('/')
            || ep.path.split('/').any(|s| s.starts_with([':', '*']))
            || methods
                .entry(&ep.method)
                .or_default()
                .insert(ep.path.clone(), ())
                .is_err()
        {
            errors.push(format!(
                "Invalid or duplicate route {} {} in {}",
                ep.method, ep.path, route.module
            ));
        }
    }
    errors
}
