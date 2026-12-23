use rustra::postgres::{DataError, Database};
#[derive(Debug, PartialEq, Eq, sqlx::FromRow)]
pub struct User {
    pub id: i64,
    pub email: String,
    pub name: String,
}

// A static query compiled against the migration and checked in with its offline metadata.
pub async fn by_id(db: &Database, id: i64) -> Result<Option<User>, DataError> {
    Ok(
        sqlx::query_as!(User, "SELECT id, email, name FROM users WHERE id = $1", id)
            .fetch_optional(db.pool())
            .await?,
    )
}

// Runtime query mapping with bound parameters.
pub async fn insert(db: &Database, email: &str, name: &str) -> Result<User, DataError> {
    Ok(sqlx::query_as::<_, User>(
        "INSERT INTO users (email, name) VALUES ($1, $2) RETURNING id, email, name",
    )
    .bind(email)
    .bind(name)
    .fetch_one(db.pool())
    .await?)
}
