//! Cache-aside with bounded local storage, per-key fill coordination and optional Redis.
use std::{
    collections::HashMap,
    hash::{BuildHasher, RandomState},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::Mutex as Gate,
    time::{Instant, timeout},
};

#[cfg(feature = "redis")]
pub mod redis;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("invalid cache namespace, key, TTL or capacity")]
    Config,
    #[error("cache unavailable")]
    Unavailable,
    #[error("source loader failed")]
    Load,
    #[error("cache operation timed out")]
    Timeout,
    #[error("cache value exceeds the configured limit")]
    TooLarge,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Outage {
    Strict,
    Bypass,
}

struct Local {
    capacity: usize,
    entries: Mutex<HashMap<String, (Instant, Vec<u8>)>>,
}
enum Backend {
    Local(Local),
    #[cfg(feature = "redis")]
    Redis(Box<redis::Store>),
}
struct Inner {
    namespace: String,
    backend: Backend,
    gates: [Gate<()>; 64],
    hash: RandomState,
    outage: Outage,
}

/// Clone this handle across request tasks so they share a single flight per key.
#[derive(Clone)]
pub struct Cache(Arc<Inner>);

fn valid(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 128
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
fn check(ttl: Duration) -> Result<(), Error> {
    if ttl < Duration::from_millis(1) || ttl > Duration::from_secs(86400) {
        return Err(Error::Config);
    }
    Ok(())
}

impl Cache {
    fn new(namespace: &str, backend: Backend, outage: Outage) -> Result<Self, Error> {
        if !valid(namespace) {
            return Err(Error::Config);
        }
        Ok(Self(Arc::new(Inner {
            namespace: namespace.into(),
            backend,
            gates: std::array::from_fn(|_| Gate::new(())),
            hash: RandomState::new(),
            outage,
        })))
    }
    pub fn local(namespace: &str, capacity: usize) -> Result<Self, Error> {
        if capacity == 0 {
            return Err(Error::Config);
        }
        Self::new(
            namespace,
            Backend::Local(Local {
                capacity,
                entries: Mutex::new(HashMap::new()),
            }),
            Outage::Strict,
        )
    }
    /// Connection establishment is lazy. Use ready() for a required dependency.
    #[cfg(feature = "redis")]
    pub fn redis(namespace: &str, url: &str, outage: Outage) -> Result<Self, Error> {
        Self::new(
            namespace,
            Backend::Redis(Box::new(redis::Store::new(url)?)),
            outage,
        )
    }
    #[cfg(feature = "redis")]
    pub fn client(&self) -> Option<&::redis::Client> {
        match &self.0.backend {
            Backend::Redis(store) => Some(&store.client),
            Backend::Local(_) => None,
        }
    }

    pub async fn ready(&self) -> Result<(), Error> {
        match &self.0.backend {
            Backend::Local(_) => Ok(()),
            #[cfg(feature = "redis")]
            Backend::Redis(store) => store.ping().await,
        }
    }

    fn key(&self, key: &str) -> Result<String, Error> {
        if !valid(key) {
            return Err(Error::Config);
        }
        Ok(format!("rustra:{{{}:{key}}}", self.0.namespace))
    }
    async fn lock(&self, key: &str) -> Result<tokio::sync::MutexGuard<'_, ()>, Error> {
        let index = self.0.hash.hash_one(key) as usize % self.0.gates.len();
        timeout(Duration::from_secs(15), self.0.gates[index].lock())
            .await
            .map_err(|_| Error::Timeout)
    }

    async fn read(&self, key: &str) -> Result<(Option<Vec<u8>>, u64), Error> {
        match &self.0.backend {
            Backend::Local(local) => {
                let mut entries = local.entries.lock().map_err(|_| Error::Unavailable)?;
                if let Some((expires, value)) = entries.get(key) {
                    if *expires > Instant::now() {
                        return Ok((Some(value.clone()), 0));
                    }
                    entries.remove(key);
                }
                Ok((None, 0))
            }
            #[cfg(feature = "redis")]
            Backend::Redis(store) => store.read(key).await,
        }
    }
    async fn write(
        &self,
        key: &str,
        value: &[u8],
        ttl: Duration,
        _generation: Option<u64>,
    ) -> Result<(), Error> {
        if value.len() > 1024 * 1024 {
            return Err(Error::TooLarge);
        }
        match &self.0.backend {
            Backend::Local(local) => {
                let mut items = local.entries.lock().map_err(|_| Error::Unavailable)?;
                if items.len() >= local.capacity
                    && !items.contains_key(key)
                    && let Some(victim) = items
                        .iter()
                        .min_by_key(|(_, v)| v.0)
                        .map(|(k, _)| k.clone())
                {
                    items.remove(&victim);
                }
                items.insert(key.to_owned(), (Instant::now() + ttl, value.to_vec()));
                Ok(())
            }
            #[cfg(feature = "redis")]
            Backend::Redis(store) => store.write(key, value, ttl, _generation).await,
        }
    }

    pub async fn get(&self, key: &str) -> Result<Option<Vec<u8>>, Error> {
        let key = self.key(key)?;
        let _guard = self.lock(&key).await?;
        Ok(self.read(&key).await?.0)
    }
    pub async fn put(&self, key: &str, value: &[u8], ttl: Duration) -> Result<(), Error> {
        check(ttl)?;
        let key = self.key(key)?;
        let _guard = self.lock(&key).await?;
        self.write(&key, value, ttl, None).await
    }
    pub async fn invalidate(&self, key: &str) -> Result<(), Error> {
        let key = self.key(key)?;
        let _guard = self.lock(&key).await?;
        match &self.0.backend {
            Backend::Local(local) => {
                local
                    .entries
                    .lock()
                    .map_err(|_| Error::Unavailable)?
                    .remove(&key);
                Ok(())
            }
            #[cfg(feature = "redis")]
            Backend::Redis(store) => store.invalidate(&key).await,
        }
    }

    /// The loader should only query the source. It must not re-enter this cache.
    pub async fn get_or_load<F, Fut>(
        &self,
        key: &str,
        ttl: Duration,
        load: F,
    ) -> Result<Vec<u8>, Error>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<Vec<u8>, Error>>,
    {
        check(ttl)?;
        let key = self.key(key)?;
        let _guard = self.lock(&key).await?;
        let generation = match self.read(&key).await {
            Ok((Some(hit), _)) => return Ok(hit),
            Ok((None, v)) => Some(v),
            Err(_) if self.0.outage == Outage::Bypass => None,
            Err(error) => return Err(error),
        };
        let value = timeout(Duration::from_secs(10), load())
            .await
            .map_err(|_| Error::Timeout)??;
        if generation.is_some() {
            let result = self.write(&key, &value, ttl, generation).await;
            if self.0.outage == Outage::Strict {
                result?;
            }
        }
        Ok(value)
    }

    /// SQL failures never mutate the cache. An invalidation error does not undo a commit.
    #[cfg(feature = "postgres")]
    pub async fn transaction<T>(
        &self,
        key: &str,
        db: &rustra_sqlx::Database,
        options: rustra_sqlx::Options,
        work: impl AsyncFnOnce(&mut rustra_sqlx::Tx<'_>) -> Result<T, rustra_sqlx::DataError>,
    ) -> Result<Committed<T>, rustra_sqlx::DataError> {
        self.key(key)
            .map_err(|_| rustra_sqlx::DataError::InvalidInput)?;
        let value = db.transaction(options, work).await?;
        Ok(Committed {
            value,
            invalidation: self.invalidate(key).await,
        })
    }
}

#[cfg(feature = "postgres")]
#[derive(Debug)]
pub struct Committed<T> {
    pub value: T,
    pub invalidation: Result<(), Error>,
}
