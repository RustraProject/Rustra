use serde_json::{Value, json};

fn operation(id: &str, status: &str, output: Value) -> Value {
    let mut op = json!({"operationId":id,"security":[{"directory":[]}],"responses":{
        (status):{"description":"Success","content":{"application/json":{"schema":output}}}
    }});
    for code in [
        "400", "401", "403", "404", "409", "413", "415", "422", "500",
    ] {
        op["responses"][code] = json!({"description":"Rejected","content":{"application/json":{
            "schema":{"type":"object","required":["error"],"properties":{"error":{"type":"string"}}}
        }}});
    }
    op
}
pub fn spec() -> Value {
    let user = json!({"$ref":"#/components/schemas/User"});
    let mut create = operation("create_user", "201", user.clone());
    create["description"] = json!("Requires the writer credential.");
    create["requestBody"] = json!({"required":true,"content":{"application/json":{"schema":{
       "type":"object","required":["name","email"],"additionalProperties":false,
       "properties":{"name":{"type":"string","minLength":1,"maxLength":100},
                     "email":{"type":"string","format":"email","maxLength":254}}
    }}}});
    let mut one = operation("get_user", "200", user.clone());
    one["parameters"] = json!([{"name":"id","in":"path","required":true,"schema":{"type":"integer","format":"int64"}}]);
    let mut list = operation("list_users", "200", json!({"type":"array","items":user}));
    list["parameters"] = json!([
       {"name":"page","in":"query","schema":{"type":"integer","minimum":1,"default":1}},
       {"name":"size","in":"query","schema":{"type":"integer","minimum":1,"maximum":100,"default":20}}
    ]);
    json!({"openapi":"3.0.3","info":{"title":"Directory","version":"1.0.0"},
        "components":{"securitySchemes":{"directory":{"type":"http","scheme":"bearer"}},
        "schemas":{"User":{"type":"object","required":["id","name"],"properties":{
          "id":{"type":"integer","format":"int64"},"name":{"type":"string"}}}}},
        "paths":{"/users":{"get":list,"post":create},"/users/{id}":{"get":one}}})
}
