//! Checked OpenAPI 3.0 contracts for Axum and deterministic local exports.
mod compare;
mod ui;
pub use ui::documentation;
mod generate;
use axum::{
    Router,
    handler::Handler,
    http::Method,
    routing::{MethodFilter, on},
};
pub use compare::{Change, Impact, compare};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Clone, Debug)]
pub struct Contract(Value);

pub(crate) fn is_verb(key: &str) -> bool {
    matches!(
        key,
        "get" | "post" | "put" | "delete" | "patch" | "head" | "options" | "trace"
    )
}

impl Contract {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let value: Value = serde_json::from_slice(bytes)
            .map_err(|e| format!("Invalid JSON at line {}, column {}", e.line(), e.column()))?;
        Self::validate(value)
    }

    fn validate(value: Value) -> Result<Self, String> {
        let schema: openapiv3::OpenAPI =
            serde_json::from_value(value.clone()).map_err(|_| "Invalid OpenAPI document")?;
        if !matches!(
            schema.openapi.as_str(),
            "3.0.0" | "3.0.1" | "3.0.2" | "3.0.3" | "3.0.4"
        ) {
            return Err("Expected OpenAPI 3.0.x".into());
        }
        let mut ids = BTreeSet::new();
        for (path, item) in value["paths"].as_object().ok_or("Missing paths")? {
            if path.starts_with("x-") {
                continue;
            }
            if !path.starts_with('/') {
                return Err(format!("Invalid path {path}"));
            }
            let item = item.as_object().ok_or("Expected path item")?;
            for (method, op) in item {
                if !is_verb(method) {
                    if !method.starts_with("x-")
                        && !matches!(
                            method.as_str(),
                            "summary" | "description" | "parameters" | "servers" | "$ref"
                        )
                    {
                        return Err(format!("Unknown path key {method}"));
                    }
                    continue;
                }
                if !op["responses"].as_object().is_some_and(|o| !o.is_empty()) {
                    return Err(format!("Missing responses for {path}"));
                }
                if let Some(id) = op["operationId"].as_str()
                    && !ids.insert(id)
                {
                    return Err(format!("Duplicate operationId {id}"));
                }
                for part in path
                    .split('/')
                    .filter(|s| s.starts_with('{') && s.ends_with('}'))
                {
                    let key = &part[1..part.len() - 1];
                    let matched = [op.get("parameters"), item.get("parameters")]
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_array)
                        .flatten()
                        .any(|param| {
                            (param["name"] == key
                                && param["in"] == "path"
                                && param["required"] == true)
                                || param.get("$ref").is_some()
                        });
                    if !matched {
                        return Err(format!("Missing required path parameter {key}"));
                    }
                }
            }
        }
        check_refs(&value, &value)?;
        Ok(Self(value))
    }
    pub fn value(&self) -> &Value {
        &self.0
    }

    pub fn to_json(&self) -> String {
        format!("{:#}\n", self.0)
    }
}

fn check_refs(root: &Value, v: &Value) -> Result<(), String> {
    match v {
        Value::Array(values) => {
            for item in values {
                check_refs(root, item)?;
            }
        }
        Value::Object(object) => {
            for (k, v) in object {
                if k == "$ref" {
                    let location = v
                        .as_str()
                        .and_then(|s| s.strip_prefix('#'))
                        .ok_or("Only local references are supported")?;
                    if root.pointer(location).is_none() {
                        return Err(format!("Unresolved reference {location}"));
                    }
                } else if !matches!(k.as_str(), "example" | "examples") {
                    check_refs(root, v)?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

/// Attach runtime handlers and manual operation metadata in one registration.
pub struct Api<S> {
    router: Router<S>,
    spec: Value,
    paths: matchit::Router<()>,
}

impl<S: Clone + Send + Sync + 'static> Api<S> {
    pub fn new(title: &str, version: &str, components: Value) -> Self {
        Self {
            router: Router::new(),
            spec: json!({"openapi":"3.0.3","info":{"title":title,"version":version},"paths":{},"components":components}),
            paths: matchit::Router::new(),
        }
    }

    pub fn operation<T: 'static>(
        mut self,
        method: Method,
        path: &str,
        handler: impl Handler<T, S>,
        metadata: Value,
    ) -> Result<Self, String> {
        let verb = method.as_str().to_lowercase();
        if !is_verb(&verb)
            || !path.starts_with('/')
            || path.split('/').any(|p| p.starts_with([':', '*']))
        {
            return Err("Invalid operation".into());
        }
        if self.spec["paths"].get(path).is_none() {
            self.paths.insert(path, ()).map_err(|e| e.to_string())?;
        }
        if self.spec["paths"][path].get(&verb).is_some() {
            return Err(format!("Duplicate {verb} {path}"));
        }
        self.spec["paths"][path][&verb] = metadata;
        let filter = MethodFilter::try_from(method).map_err(|e| e.to_string())?;
        self.router = self.router.route(path, on(filter, handler));
        Ok(self)
    }

    pub fn finish(self, state: S) -> Result<(Router, Contract), String> {
        Ok((
            self.router.with_state(state),
            Contract::validate(self.spec)?,
        ))
    }
}
