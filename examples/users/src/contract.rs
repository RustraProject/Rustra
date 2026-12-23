use super::{Users, create, get_one, list};
use rustra::{
    openapi::{Api, Contract},
    web::{Router, http::Method},
};
use serde_json::{Value, json};

fn operation(id: &str, status: u16, output: Value, errors: &[u16]) -> Value {
    let mut op = json!({"operationId":id,"security":[],"responses":{}});
    op["responses"][status.to_string()] =
        json!({"description":"Success","content":{"application/json":{"schema":output}}});
    for error in errors {
        op["responses"][error.to_string()] = json!({"description":"Request failure","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Problem"}}}});
    }
    op
}

pub fn build() -> Result<(Router, Contract), String> {
    let user = json!({"$ref":"#/components/schemas/User"});
    let components = json!({"schemas":{
        "User":{"type":"object","required":["id","name"],"properties":{
            "id":{"type":"integer","format":"int64","minimum":1},
            "name":{"type":"string","minLength":1}
        }},
        "CreateUser":{"type":"object","required":["name","email"],"properties":{
            "email":{"type":"string","format":"email"},
            "name":{"type":"string","minLength":1,"pattern":"\\S"}
        }},
        "Problem":{"type":"object","required":["code","trace_id","message"],"properties":{
            "code":{"type":"string"},"trace_id":{"type":"string"},"message":{"type":"string"},
            "fields":{"type":"array","items":{"type":"object","properties":{"field":{"type":"string"},"code":{"type":"string"}}}}
        }}
    }});
    let mut get = operation("get_user", 200, user.clone(), &[400, 404, 500]);
    get["parameters"] = json!([{"name":"id","in":"path","required":true,"schema":{"type":"integer","format":"int64","minimum":0}}]);
    let mut post = operation(
        "create_user",
        201,
        user.clone(),
        &[400, 409, 413, 415, 422, 500],
    );
    post["requestBody"] = json!({"required":true,"content":{"application/json":{
        "schema":{"$ref":"#/components/schemas/CreateUser"},
        "example":{"email":"sample@example.test","name":"Sam"}
    }}});
    let mut page = operation(
        "list_users",
        200,
        json!({"type":"array","items":user}),
        &[400, 422, 500],
    );
    page["parameters"] = json!([
        {"name":"page","in":"query","schema":{"type":"integer","default":1,"minimum":1}},
        {"name":"size","in":"query","schema":{"type":"integer","default":20,"minimum":1,"maximum":100}}
    ]);
    Api::new("Rustra users", "0.1.0", components)
        .operation(Method::GET, "/users", list, page)?
        .operation(Method::POST, "/users", create, post)?
        .operation(Method::GET, "/users/{id}", get_one, get)?
        .finish(Users::default())
}
