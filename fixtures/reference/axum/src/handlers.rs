use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode as Code,
};
use directory_core::{self as core, Input, PgPool, User};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    page: Option<u32>,
    size: Option<u16>,
}
pub async fn create(
    State(pool): State<PgPool>,
    Json(input): Json<Input>,
) -> Result<(Code, Json<User>), Code> {
    if !core::valid_name(&input.name) || !core::valid_email(&input.email) {
        return Err(Code::UNPROCESSABLE_ENTITY);
    }
    Ok((Code::CREATED, Json(core::insert(&pool, input).await?)))
}
pub async fn list(
    State(pool): State<PgPool>,
    Query(p): Query<Page>,
) -> Result<Json<Vec<User>>, Code> {
    let size = p.size.unwrap_or(20) as usize;
    if !(1..=100).contains(&size) {
        return Err(Code::UNPROCESSABLE_ENTITY);
    }
    let start = (p.page.unwrap_or(1) as usize)
        .checked_sub(1)
        .and_then(|i| i.checked_mul(size))
        .ok_or(Code::UNPROCESSABLE_ENTITY)?;
    core::page(&pool, start, size).await
}
pub async fn one(State(pool): State<PgPool>, Path(id): Path<i64>) -> Result<Json<User>, Code> {
    core::find(&pool, id).await
}
