//! P18.08 control, compiled only in a disposable copy by the lab launcher.
use sqlx::PgConnection;

pub(crate) async fn change(conn: &mut PgConnection) -> Result<(), sqlx::Error> {
    let id: i64 = sqlx::query_scalar("INSERT INTO orders(sku) VALUES (1) RETURNING id")
        .fetch_one(&mut *conn)
        .await?;
    sqlx::query_scalar::<_, i32>(
        "UPDATE inventory SET stock=stock-1 WHERE id=1 AND stock>0 RETURNING stock",
    )
    .fetch_one(&mut *conn)
    .await?;
    sqlx::query("INSERT INTO outbox(order_id) VALUES ($1)")
        .bind(id)
        .execute(conn)
        .await?;
    Ok(())
}
