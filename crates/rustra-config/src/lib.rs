//! Layered application settings with explicit data sources.
mod environment;
mod sources;
pub use environment::Environment;
use serde::{Deserialize, de::DeserializeOwned};
pub use sources::Config;
use std::{
    fmt,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::PathBuf,
};
use toml::Value;

#[derive(Clone, Copy, Debug)]
pub enum Profile {
    Dev,
    Test,
    Prod,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Cannot read settings at {0}")]
    Read(PathBuf),
    #[error("Invalid .env file. Check the syntax of the local environment settings.")]
    Dotenv,
    #[error("Invalid application TOML")]
    Syntax,
    #[error("Expected --section.key=value with a valid key")]
    Argument,
    #[error("Unknown or invalid setting in {0}")]
    Invalid(&'static str),
    #[error("Required environment variable {0} is missing")]
    MissingVariable(String),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Server {
    pub host: IpAddr,
    pub port: u16,
    pub shutdown_ms: u64,
}

impl Default for Server {
    fn default() -> Self {
        Self {
            host: Ipv4Addr::LOCALHOST.into(),
            port: 8080,
            shutdown_ms: 30_000,
        }
    }
}

impl Server {
    pub fn address(&self) -> SocketAddr {
        SocketAddr::new(self.host, self.port)
    }
}

/// Validated values. Debug only exposes the public server fields.
pub struct Settings {
    server: Server,
    values: Value,
}
impl Settings {
    pub fn server(&self) -> &Server {
        &self.server
    }
    pub fn section<T: DeserializeOwned>(&self, name: &'static str) -> Result<T, Error> {
        self.values
            .get(name)
            .ok_or(Error::Invalid(name))?
            .clone()
            .try_into()
            .map_err(|_| Error::Invalid(name))
    }
    pub fn redacted(&self) -> String {
        format!(
            "server.address={} server.shutdown_ms={} other=[redacted]",
            self.server.address(),
            self.server.shutdown_ms
        )
    }
}
impl fmt::Debug for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.redacted())
    }
}
