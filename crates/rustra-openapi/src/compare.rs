use super::Contract;
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Impact {
    Review,
    Breaking,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Change {
    pub impact: Impact,
    pub location: String,
    pub reason: &'static str,
}

pub fn compare(old: &Contract, new: &Contract) -> Vec<Change> {
    let mut changes = Vec::new();
    walk(old.value(), new.value(), "", &mut changes);
    changes.sort_by(|a, b| a.location.cmp(&b.location));
    changes
}

fn step(path: &str, key: &str) -> String {
    format!("{path}/{}", key.replace('~', "~0").replace('/', "~1"))
}
fn walk(old: &Value, new: &Value, path: &str, out: &mut Vec<Change>) {
    if old == new || path == "/info/version" {
        return;
    }
    let change = |impact, location: String, reason| Change {
        impact,
        location,
        reason,
    };
    if let (Some(a), Some(b)) = (old.as_object(), new.as_object()) {
        for (key, before) in a {
            if matches!(
                key.as_str(),
                "description" | "summary" | "example" | "examples" | "tags" | "title"
            ) && !path.ends_with("/properties")
            {
                continue;
            }
            let ptr = step(path, key);
            match b.get(key) {
                Some(after) => walk(before, after, &ptr, out),
                None => {
                    let definite = path == "/paths"
                        || path.ends_with("/properties")
                        || path.ends_with("/responses")
                        || (path.starts_with("/paths/")
                            && path.matches('/').count() == 2
                            && super::is_verb(key));
                    out.push(change(
                        if definite {
                            Impact::Breaking
                        } else {
                            Impact::Review
                        },
                        ptr,
                        "removed",
                    ));
                }
            }
        }
        for (key, after) in b.iter().filter(|(k, _)| !a.contains_key(*k)) {
            if path == "/paths"
                || path.ends_with("/properties")
                || path == "/components/schemas"
                || (path.starts_with("/paths/")
                    && path.matches('/').count() == 2
                    && super::is_verb(key))
                || matches!(
                    key.as_str(),
                    "description" | "example" | "examples" | "title" | "summary" | "tags"
                )
            {
                continue;
            }
            let ptr = step(path, key);
            if key == "required"
                && (after == true || after.as_array().is_some_and(|v| !v.is_empty()))
            {
                out.push(change(Impact::Breaking, ptr, "new required input"));
            } else if key == "requestBody" && after["required"] == true {
                out.push(change(Impact::Breaking, ptr, "body became required"));
            } else if key == "parameters" && after.is_array() {
                walk(&Value::Array(Vec::new()), after, &ptr, out);
            } else if key == "properties" && after.is_object() {
                continue;
            } else {
                out.push(change(Impact::Review, ptr, "new constraint or metadata"));
            }
        }
    } else if path.ends_with("/required") && old.is_array() && new.is_array() {
        let a = old.as_array().unwrap();
        let b = new.as_array().unwrap();
        for field in b.iter().filter(|x| !a.contains(x)) {
            out.push(change(
                Impact::Breaking,
                step(path, field.as_str().unwrap_or("?")),
                "field became required",
            ));
        }
        if a.iter().any(|x| !b.contains(x)) {
            out.push(change(
                Impact::Review,
                path.to_owned(),
                "requirement removed",
            ));
        }
    } else if path.ends_with("/type") || (path.ends_with("/required") && new == true) {
        out.push(change(
            Impact::Breaking,
            path.into(),
            "incompatible type or required flag",
        ));
    } else if path.ends_with("/parameters") && old.is_array() && new.is_array() {
        let a = old.as_array().unwrap();
        let b = new.as_array().unwrap();
        let same = |p: &Value, q: &Value| {
            p["name"] == q["name"] && p["in"] == q["in"] && p["$ref"] == q["$ref"]
        };
        for prior in a {
            let at = step(path, prior["name"].as_str().unwrap_or("$ref"));
            if let Some(after) = b.iter().find(|q| same(q, prior)) {
                walk(prior, after, &at, out);
            } else {
                out.push(change(Impact::Breaking, at, "parameter removed"));
            }
        }
        for added in b.iter().filter(|q| !a.iter().any(|p| same(p, q))) {
            if added["required"] == true {
                out.push(change(
                    Impact::Breaking,
                    path.into(),
                    "required parameter added",
                ));
            } else if added.get("$ref").is_some() {
                out.push(change(
                    Impact::Review,
                    path.into(),
                    "unresolved parameter change",
                ));
            }
        }
    } else {
        out.push(change(
            Impact::Review,
            path.into(),
            "unclassified contract change",
        ));
    }
}
