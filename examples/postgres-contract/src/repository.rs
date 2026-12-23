use rustra::{
    Entity,
    postgres::{DataError, Database, PgConnection},
    query,
};

#[derive(Entity, Debug, Default, PartialEq, Eq, sqlx::FromRow)]
#[entity(table = "contacts")]
struct Contact {
    #[column(key, generated)]
    id: i64,
    #[column(length = 128, unique)]
    email: String,
    #[column(length = 64)]
    name: String,
    #[column(created)]
    created_ms: i64,
    #[column(updated)]
    updated_ms: i64,
}

#[query("SELECT id, email, name, created_ms, updated_ms FROM contacts WHERE name = $1 ORDER BY id")]
async fn named(conn: &mut PgConnection, name: &str) -> Result<Vec<Contact>, DataError>;

pub async fn verify(db: &Database) -> Result<(), DataError> {
    let mut conn = db.pool().acquire().await?;
    let draft = Contact {
        email: "z@example.test".into(),
        name: "Before".into(),
        ..Contact::default()
    };
    let mut row = draft.insert(&mut conn).await?;
    assert!(row.id > 0 && row.created_ms > 0);
    assert_eq!(Contact::TABLE, "contacts");
    assert_eq!(draft.insert(&mut conn).await, Err(DataError::Conflict));
    assert!(Contact::exists_by_email(&mut conn, &row.email).await?);
    assert_eq!(
        Contact::find_by_email(&mut conn, &row.email)
            .await?
            .as_ref(),
        Some(&row)
    );
    row.name = "After".into();
    let updated = row.update(&mut conn).await?.unwrap();
    assert_eq!(updated.created_ms, row.created_ms);
    assert!(updated.updated_ms >= row.updated_ms);
    assert_eq!(
        Contact::find_by_id(&mut conn, row.id).await?.as_ref(),
        Some(&updated)
    );
    assert_eq!(named(&mut conn, "After").await?, [updated]);
    assert!(named(&mut conn, "unmatched'").await?.is_empty());
    let other = Contact {
        email: "a@example.test".into(),
        name: "A".into(),
        ..Contact::default()
    }
    .insert(&mut conn)
    .await?;
    assert_eq!(
        Contact::page(&mut conn, "email", true, 1, 1).await?,
        [other]
    );
    assert_eq!(
        Contact::page(&mut conn, "not_a_column", false, 10, 0).await,
        Err(DataError::InvalidInput)
    );
    row.name = "x".repeat(65);
    assert_eq!(row.update(&mut conn).await, Err(DataError::InvalidInput));
    assert!(Contact::delete_by_id(&mut conn, row.id).await?);
    assert!(!Contact::delete_by_id(&mut conn, row.id).await?);
    println!(
        "Passed: generated CRUD, timestamps, custom filter, unique finder, length and sort allowlist"
    );
    Ok(())
}
