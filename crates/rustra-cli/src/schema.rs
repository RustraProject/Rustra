//! Only inspect public base tables via a test connection in a read-only transaction.
use crate::catalog::identifier;
use sqlx::{ConnectOptions, Connection, PgConnection, postgres::PgConnectOptions};
use std::fmt::Write;

pub struct Model {
    pub entity: String,
    pub repository: String,
}

pub fn inspect(table: &str, ty: &str) -> Result<Model, String> {
    if !identifier(table) || table.len() > 63 {
        return Err("Invalid public table identifier".into());
    }
    let url = std::env::var("RUSTRA_TEST_DATABASE_URL")
        .map_err(|_| "Set RUSTRA_TEST_DATABASE_URL for schema generation")?;
    let options = url
        .parse::<PgConnectOptions>()
        .map_err(|_| "Invalid test database URL")?
        .disable_statement_logging()
        .options([("statement_timeout", "5000")]);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let rows = rt
        .block_on(async {
            tokio::time::timeout(std::time::Duration::from_secs(12), columns(options, table)).await
        })
        .map_err(|_| "Schema inspection timed out")?
        .map_err(|_| "Cannot read PostgreSQL test schema")?;
    if rows.is_empty() {
        return Err(format!("Missing or inaccessible public table {table}"));
    }
    let mut fields = String::new();
    let mut names = vec![];
    let mut keys = vec![];
    for (name, kind, nullable, key) in rows {
        if !identifier(&name) {
            return Err(format!("Unsupported column name {name}"));
        }
        let rust = match kind.as_str() {
            "bigint" => "i64",
            "integer" => "i32",
            "smallint" => "i16",
            "boolean" => "bool",
            "text" | "character varying" => "String",
            _ => return Err(format!("Unsupported type {kind} for {name}")),
        };
        if [
            "password",
            "secret",
            "token",
            "credential",
            "private_key",
            "api_key",
            "hash",
        ]
        .iter()
        .any(|token| name.contains(token))
        {
            fields.push_str("    #[serde(skip_serializing)]\n");
        }
        let field = if nullable {
            format!("Option<{rust}>")
        } else {
            rust.to_string()
        };
        writeln!(fields, "    pub {name}: {field},").unwrap();
        let column = format!("\"{name}\"");
        if key {
            keys.push(column.clone());
        }
        names.push(column);
    }
    if keys.is_empty() {
        return Err("Require a visible primary key for stable ordering".into());
    }
    let sql = format!(
        "SELECT {} FROM public.\"{table}\" ORDER BY {} LIMIT 100",
        names.join(", "),
        keys.join(", ")
    );
    Ok(Model {
        entity: format!(
            "#[derive(Clone,serde::Serialize,sqlx::FromRow)]\npub struct {ty} {{\n{fields}}}\n"
        ),
        repository: format!(
            r#"use super::entity::{ty};
use axum::http::StatusCode;

pub async fn list(state:&crate::AppState)->Result<Vec<{ty}>,StatusCode>{{
    sqlx::query_as::<_,{ty}>({sql:?}).fetch_all(state).await.map_err(|_|StatusCode::INTERNAL_SERVER_ERROR)
}}
"#
        ),
    })
}

async fn columns(
    options: PgConnectOptions,
    table: &str,
) -> Result<Vec<(String, String, bool, bool)>, sqlx::Error> {
    let mut connection = PgConnection::connect_with(&options).await?;
    let mut tx = connection.begin().await?;
    sqlx::query("SET TRANSACTION READ ONLY")
        .execute(&mut *tx)
        .await?;
    let rows=sqlx::query_as(
        "SELECT c.column_name::text, c.data_type::text, c.is_nullable = 'YES',
          EXISTS (SELECT 1 FROM pg_catalog.pg_index i
                  JOIN pg_catalog.pg_attribute a ON a.attrelid=i.indrelid AND a.attnum=ANY(i.indkey)
                  WHERE i.indisprimary AND i.indrelid=pg_catalog.to_regclass(pg_catalog.format('public.%I', c.table_name))
                    AND a.attname=c.column_name)
         FROM information_schema.columns c
         JOIN information_schema.tables t USING(table_schema,table_name)
         WHERE c.table_schema='public' AND c.table_name=$1 AND t.table_type='BASE TABLE'
         ORDER BY c.ordinal_position"
    ).bind(table).fetch_all(&mut *tx).await?;
    tx.rollback().await?;
    Ok(rows)
}
