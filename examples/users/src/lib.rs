//! In-memory HTTP contract sample. Data is scoped to one application.
pub mod contract;
use rustra::{error::protect, prelude::*, web::extract::State};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

#[derive(Deserialize, Validate)]
struct CreateUser {
    #[validate(non_empty)]
    name: String,
    #[validate(custom=valid_contact)]
    email: String,
}

fn valid_contact(text: &str) -> bool {
    text.split_once('@').is_some_and(|(local, domain)| {
        !local.is_empty()
            && domain.contains('.')
            && !domain.contains('@')
            && !text.contains(char::is_whitespace)
    })
}

#[derive(ApiError)]
enum UserError {
    #[api(status = 404, code = "user_not_found")]
    Absent,
    #[api(status = 409, code = "email_taken")]
    Duplicate,
}

#[derive(Clone, Serialize)]
struct User {
    id: usize,
    name: String,
    #[serde(skip)]
    email: String,
}
type Users = Arc<Mutex<Vec<User>>>;

async fn create(
    State(users): State<Users>,
    input: Validated<CreateUser>,
) -> ApiResult<Created<User>> {
    let data = input.into_inner();
    let mut users = users.lock().map_err(|_| ApiError::internal())?;
    if users.iter().any(|u| u.email == data.email) {
        return Err(UserError::Duplicate.into());
    }
    let user = User {
        id: users.len() + 1,
        name: data.name,
        email: data.email,
    };
    users.push(user.clone());
    Ok(Created(user))
}

async fn get_one(State(users): State<Users>, Path(id): Path<usize>) -> ApiResult<Json<User>> {
    let users = users.lock().map_err(|_| ApiError::internal())?;
    let user = users.iter().find(|u| u.id == id).ok_or(UserError::Absent)?;
    Ok(Json(user.clone()))
}

async fn list(
    State(users): State<Users>,
    Query(page): Query<Pagination>,
) -> ApiResult<Json<Vec<User>>> {
    let (offset, size) = page.bounds()?;
    let users = users.lock().map_err(|_| ApiError::internal())?;
    Ok(Json(
        users.iter().skip(offset).take(size).cloned().collect(),
    ))
}

pub fn app() -> App {
    with_docs(None).expect("static users contract")
}

pub fn with_docs(assets: Option<&std::path::Path>) -> std::io::Result<App> {
    let (mut router, spec) = contract::build().map_err(std::io::Error::other)?;
    if let Some(dir) = assets {
        router = router.merge(rustra::openapi::documentation(spec, dir)?);
    }
    Ok(App::new().merge(protect(router, 4096)))
}
