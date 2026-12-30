use axum::{
    extract::State,
    http::{Method, StatusCode},
    middleware,
};
use directory_core::{self as core, Input, PgPool, Result, User, valid_email, valid_name};
use rustra::{openapi::Api, prelude::*};
use serde::Deserialize;

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
struct Create {
    #[validate(custom=valid_name)]
    name: String,
    #[validate(custom=valid_email)]
    email: String,
}
async fn create(
    State(pool): State<PgPool>,
    input: Validated<Create>,
) -> std::result::Result<Created<User>, StatusCode> {
    let Create { name, email } = input.into_inner();
    core::insert(&pool, Input { name, email })
        .await
        .map(Created)
}
async fn list(
    State(pool): State<PgPool>,
    Query(p): Query<Pagination>,
) -> ApiResult<Json<Vec<User>>> {
    let (start, size) = p.bounds()?;
    core::page(&pool, start, size)
        .await
        .map_err(ApiError::status)
}
async fn one(
    State(pool): State<PgPool>,
    Path(id): Path<i64>,
) -> std::result::Result<Json<User>, StatusCode> {
    core::find(&pool, id).await
}

#[tokio::main]
async fn main() -> Result {
    let Some(pool) = core::connect().await? else {
        return Ok(());
    };
    let spec = core::schema::spec();
    let paths = &spec["paths"];
    let (users, contract) = Api::new("Directory", "1.0.0", spec["components"].clone())
        .operation(Method::GET, "/users", list, paths["/users"]["get"].clone())?
        .operation(
            Method::POST,
            "/users",
            create,
            paths["/users"]["post"].clone(),
        )?
        .operation(
            Method::GET,
            "/users/{id}",
            one,
            paths["/users/{id}"]["get"].clone(),
        )?
        .finish(pool)?;
    if contract.value() != &spec {
        return Err("Registration differs from exported contract".into());
    }
    let router = core::protect(users)?
        .route(
            "/openapi.json",
            get(move || async move { Json(contract.value().clone()) }),
        )
        .layer(middleware::from_fn(core::errors));
    App::new()
        .merge(router)
        .serve_on(core::listen().await?, async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
