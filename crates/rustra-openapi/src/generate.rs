use crate::{Contract, is_verb};
use serde_json::json;
use std::collections::BTreeMap;
use std::fmt::Write;

impl Contract {
    /// Generate clients for the current JSON profile. Reject unsupported shapes explicitly.
    pub fn artifacts(&self) -> Result<BTreeMap<&'static str, String>, String> {
        let mut rust = String::from(include_str!("templates/client.rs.txt"));
        let mut java = String::from(include_str!("templates/Client.java.txt"));
        let mut ts = String::from(include_str!("templates/client.ts.txt"));
        let mut items = Vec::new();
        for (path, item) in self.value()["paths"].as_object().unwrap() {
            if path.starts_with("x-") {
                continue;
            }
            if !path
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"/_-{}".contains(&c))
                || path.starts_with("//")
            {
                return Err(format!("Unsupported client path {path}"));
            }
            if item.get("parameters").is_some() || item.get("$ref").is_some() {
                return Err("Use operation-level parameters".into());
            }
            for (method, op) in item.as_object().unwrap().iter().filter(|(k, _)| is_verb(k)) {
                let id = op["operationId"].as_str().ok_or("Missing operationId")?;
                if !id.starts_with(|c: char| c.is_ascii_lowercase())
                    || !id
                        .bytes()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
                {
                    return Err(format!("Use a snake_case operationId for {path}"));
                }
                let params = op["parameters"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let mut query = false;
                for p in params {
                    match p["in"].as_str() {
                        Some("query") if p["required"] != true => query = true,
                        Some("path") if p["name"] == "id" && p["schema"]["type"] == "integer" => {}
                        _ => return Err(format!("Unsupported parameter for {id}")),
                    }
                }
                let body = op.get("requestBody").is_some();
                let has_id = path.contains("{id}");
                if path.replace("{id}", "").contains(['{', '}'])
                    || !matches!(method.as_str(), "get" | "post" | "put" | "delete" | "patch")
                    || (body
                        && op
                            .pointer("/requestBody/content/application~1json")
                            .is_none())
                {
                    return Err(format!("Unsupported client shape {id}"));
                }
                let verb = method.to_uppercase();
                let mut postman = json!({"name":id,"request":{"method":verb,"url":format!("{{{{baseUrl}}}}{}",path.replace("{id}","{{id}}"))}});
                if body {
                    let example = &op["requestBody"]["content"]["application/json"]["example"];
                    postman["request"]["body"] = json!({"mode":"raw","raw":example.to_string(),"options":{"raw":{"language":"json"}}});
                }
                items.push(postman);
                let mut rs_args = Vec::new();
                let mut java_args = Vec::new();
                let mut ts_args = Vec::new();
                if has_id {
                    rs_args.push("id: i64");
                    java_args.push("long id");
                    ts_args.push("id: number");
                }
                if query {
                    rs_args.push("query: &str");
                    java_args.push("String query");
                    ts_args.push("query: string");
                }
                if body {
                    rs_args.push("json: &str");
                    java_args.push("String json");
                    ts_args.push("json: string");
                }
                let rs_params = rs_args
                    .iter()
                    .map(|arg| format!(", {arg}"))
                    .collect::<String>();
                let rs_query = if query { "query" } else { "\"\"" };
                let rs_body = if body {
                    ".header(\"content-type\",\"application/json\").body(json.to_owned())"
                } else {
                    ""
                };
                writeln!(rust,"    pub fn {id}(&self{rs_params}) -> reqwest::Result<reqwest::blocking::Response> {{\n        let url = self.url(&format!(\"{path}\"), {rs_query});\n        self.http.{method}(url){rs_body}.send()\n    }}").unwrap();
                let js_path = if has_id {
                    format!("\"{path}\".replace(\"{{id}}\", String(id))")
                } else {
                    format!("\"{path}\"")
                };
                let java_path = if has_id {
                    format!("\"{path}\".replace(\"{{id}}\", Long.toString(id))")
                } else {
                    format!("\"{path}\"")
                };
                let payload = if body { "json" } else { "null" };
                writeln!(java,"    public HttpResponse<String> {id}({}) throws Exception {{ return call(\"{verb}\", {java_path}, {rs_query}, {payload}); }}",java_args.join(", ")).unwrap();
                writeln!(ts,"  {id}({}): Promise<Response> {{ return this.call(\"{verb}\", {js_path}, {rs_query}, {payload}); }}",ts_args.join(", ")).unwrap();
            }
        }
        for output in [&mut rust, &mut java, &mut ts] {
            output.push_str("}\n");
        }
        let collection = json!({"info":{"name":self.value()["info"]["title"],"schema":"https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},"item":items,"variable":[{"key":"id","value":"1"},{"key":"baseUrl","value":"http://127.0.0.1:8080"}]});
        Ok(BTreeMap::from([
            ("openapi.json", self.to_json()),
            ("postman.json", format!("{collection:#}\n")),
            ("client.rs", rust),
            ("Client.java", java),
            ("client.ts", ts),
        ]))
    }
}
