//! Resolve explicitly configured origins into bounded, immutable endpoint snapshots.
use std::{net::SocketAddr, path::PathBuf};
use tokio::{io::AsyncReadExt, net::lookup_host};
use url::{Host, Url};

pub const MAX_ENDPOINTS: usize = 32;
const MAX_REGISTRY_BYTES: u64 = 32 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("invalid upstream origin or empty registry")]
    Invalid,
    #[error("registry or DNS lookup unavailable")]
    Unavailable,
    #[error("service discovery limit exceeded")]
    Limit,
}

/// Only discovery can construct an endpoint. Keep the DNS name for Host and TLS.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Endpoint {
    origin: Url,
    address: SocketAddr,
}
impl Endpoint {
    pub fn origin(&self) -> &Url {
        &self.origin
    }
    pub fn address(&self) -> SocketAddr {
        self.address
    }
}

fn parse(raw: &str) -> Result<Url, Error> {
    if raw.len() > 512 || raw.bytes().any(|c| !c.is_ascii_graphic()) {
        return Err(Error::Invalid);
    }
    let (_, authority) = raw.split_once("://").ok_or(Error::Invalid)?;
    let authority = authority.strip_suffix('/').unwrap_or(authority);
    if authority.is_empty()
        || authority.contains(['@', '/', '\\', '#', '?', '%'])
        || authority.ends_with(':')
    {
        return Err(Error::Invalid);
    }
    let url = Url::parse(raw).map_err(|_| Error::Invalid)?;
    if !matches!(url.scheme(), "http" | "https")
        || url.port_or_known_default().is_none_or(|p| p == 0)
        || url.host().is_none()
        || url.path() != "/"
        || url.fragment().is_some()
        || url.query().is_some()
    {
        return Err(Error::Invalid);
    }
    if let Some(Host::Domain(domain)) = url.host()
        && (domain.len() > 253
            || domain.trim_end_matches('.').split('.').any(|label| {
                label.is_empty()
                    || label.len() > 63
                    || label.starts_with('-')
                    || label.ends_with('-')
                    || !label
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'-')
            }))
    {
        return Err(Error::Invalid);
    }
    Ok(url)
}

fn origins(values: &[String]) -> Result<Vec<Url>, Error> {
    if values.is_empty() {
        return Err(Error::Invalid);
    }
    if values.len() > MAX_ENDPOINTS {
        return Err(Error::Limit);
    }
    values.iter().map(|value| parse(value)).collect()
}

#[derive(Clone)]
enum Source {
    Hosts(Vec<Url>),
    Registry(PathBuf),
}
#[derive(Clone)]
pub struct Discovery(Source);
impl Discovery {
    /// Resolve literals and DNS names using the operating system resolver.
    pub fn hosts(values: &[&str]) -> Result<Self, Error> {
        if values.is_empty() {
            return Err(Error::Invalid);
        }
        if values.len() > MAX_ENDPOINTS {
            return Err(Error::Limit);
        }
        let origins = values.iter().map(|v| parse(v)).collect::<Result<_, _>>()?;
        Ok(Self(Source::Hosts(origins)))
    }
    /// Read a deployment-owned JSON array of origins on each refresh.
    pub fn registry(path: impl Into<PathBuf>) -> Result<Self, Error> {
        let path = path.into();
        if !path.is_absolute() {
            return Err(Error::Invalid);
        }
        Ok(Self(Source::Registry(path)))
    }
    pub async fn discover(&self) -> Result<Vec<Endpoint>, Error> {
        let hosts = match &self.0 {
            Source::Hosts(hosts) => hosts.clone(),
            Source::Registry(path) => {
                let mut bytes = Vec::new();
                tokio::fs::File::open(path)
                    .await
                    .map_err(|_| Error::Unavailable)?
                    .take(MAX_REGISTRY_BYTES + 1)
                    .read_to_end(&mut bytes)
                    .await
                    .map_err(|_| Error::Unavailable)?;
                if bytes.len() as u64 > MAX_REGISTRY_BYTES {
                    return Err(Error::Limit);
                }
                let values: Vec<String> =
                    serde_json::from_slice(&bytes).map_err(|_| Error::Invalid)?;
                origins(&values)?
            }
        };
        let mut endpoints = Vec::new();
        for origin in hosts {
            let port = origin.port_or_known_default().ok_or(Error::Invalid)?;
            let mut add = |address: SocketAddr| -> Result<(), Error> {
                if address.ip().is_unspecified() || address.ip().is_multicast() {
                    return Err(Error::Invalid);
                }
                let endpoint = Endpoint {
                    origin: origin.clone(),
                    address,
                };
                if !endpoints.contains(&endpoint) {
                    if endpoints.len() == MAX_ENDPOINTS {
                        return Err(Error::Limit);
                    }
                    endpoints.push(endpoint);
                }
                Ok(())
            };
            match origin.host().ok_or(Error::Invalid)? {
                Host::Ipv4(ip) => add(SocketAddr::new(ip.into(), port))?,
                Host::Ipv6(ip) => add(SocketAddr::new(ip.into(), port))?,
                Host::Domain(name) => {
                    let mut addresses = lookup_host((name, port))
                        .await
                        .map_err(|_| Error::Unavailable)?;
                    add(addresses.next().ok_or(Error::Unavailable)?)?;
                    for address in addresses {
                        add(address)?;
                    }
                }
            }
        }
        Ok(endpoints)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_origins() {
        for value in [
            "ftp://host",
            "http://u@host",
            "http://host:0",
            "http://host/a",
            "http://host/..",
            "http://host?q=x",
            "http://host#f",
            "http://host\\bad",
            "http://-bad.test",
            "http://a b",
        ] {
            assert!(Discovery::hosts(&[value]).is_err());
        }
        assert!(Discovery::hosts(&[]).is_err());
        assert!(Discovery::hosts(&["http://a"; MAX_ENDPOINTS + 1]).is_err());
        assert!(Discovery::registry("relative").is_err());
    }
    #[tokio::test]
    async fn literal_and_system_lookup() {
        let values = Discovery::hosts(&["http://localhost:9000", "http://localhost:9000"])
            .unwrap()
            .discover()
            .await
            .unwrap();
        assert!(!values.is_empty());
        assert!(
            values
                .iter()
                .all(|e| e.address().ip().is_loopback() && e.address().port() == 9000)
        );
        let v6 = Discovery::hosts(&["https://[::1]/", "https://[::1]"])
            .unwrap()
            .discover()
            .await
            .unwrap();
        assert_eq!(v6.len(), 1);
        assert_eq!(v6[0].address().port(), 443);
        assert_eq!(
            Discovery::hosts(&["http://0.0.0.0"])
                .unwrap()
                .discover()
                .await,
            Err(Error::Invalid)
        );
    }
    #[tokio::test]
    async fn reject_large_or_partial_registry() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("origins.json");
        let source = Discovery::registry(&p).unwrap();
        std::fs::write(&p, vec![0; MAX_REGISTRY_BYTES as usize + 1]).unwrap();
        assert_eq!(source.discover().await, Err(Error::Limit));
        std::fs::write(p, r#"["http://127.0.0.1:8000","https://bad/path"]"#).unwrap();
        assert_eq!(source.discover().await, Err(Error::Invalid));
    }
}
