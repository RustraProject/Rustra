//! Fail-closed HTTP policies with OIDC login and bearer access tokens.
pub mod audit;
pub mod authorization;
pub mod cors;
mod middleware;
pub mod oauth2;
pub mod oidc;
pub mod rate_limit;
pub mod session;
pub use middleware::Security;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("Invalid security configuration")]
    Config,
    #[error("Invalid or expired credential")]
    Invalid,
    #[error("Identity service unavailable")]
    Unavailable,
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(u64::MAX, |d| d.as_secs())
}
fn single<'a>(headers: &'a axum::http::HeaderMap, key: &str) -> Result<Option<&'a str>, Error> {
    let mut values = headers.get_all(key).iter();
    let value = values
        .next()
        .map(|v| v.to_str().map_err(|_| Error::Invalid))
        .transpose()?;
    if values.next().is_some() {
        return Err(Error::Invalid);
    }
    Ok(value)
}
