//! Repository declaration checks.
//!
//! Ambiguous keys are rejected during macro expansion.
//! ```compile_fail
//! #[derive(rustra::Entity)]
//! #[entity(table="example")]
//! struct Example {
//!     #[column(key)] id: i64,
//!     #[column(key)] other_id: i64,
//! }
//! ```
//!
//! Every SQL parameter needs a matching function argument.
//! ```compile_fail
//! #[rustra::query("SELECT name FROM contacts WHERE id=$2")]
//! async fn names(c:&mut sqlx::PgConnection,id:i64)->Result<Vec<(String,)>,rustra::postgres::DataError>;
//! ```
