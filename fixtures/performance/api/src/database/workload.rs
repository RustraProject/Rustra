use sqlx::PgConnection;

pub(crate) async fn change(conn: &mut PgConnection) -> Result<(), sqlx::Error> {
    // Chain the mutations through RETURNING. A failed reservation produces
    // neither an order nor an event, and fetch_one propagates RowNotFound.
    sqlx::query_scalar::<_, i64>(
        "WITH reserved AS (
            UPDATE inventory SET stock=stock-1 WHERE id=1 AND stock>0 RETURNING id
         ), placed AS (
            INSERT INTO orders(sku) SELECT id FROM reserved RETURNING id
         )
         INSERT INTO outbox(order_id) SELECT id FROM placed RETURNING order_id",
    )
    .fetch_one(conn)
    .await?;
    Ok(())
}
