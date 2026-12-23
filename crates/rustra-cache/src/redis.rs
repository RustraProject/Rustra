//! Redis-specific transport. The Redis client remains available for native commands.
use super::Error;
pub use ::redis as driver;
use driver::{Client, Cmd, FromRedisValue, aio::MultiplexedConnection};
use std::{collections::HashSet, sync::Mutex, time::Duration};
use tokio::time::timeout;

const LIMIT: Duration = Duration::from_millis(750);
// The generation outlives the loader deadline. A concurrent invalidation rejects a late fill.
const SAVE: &str = r#"
local current = redis.call('GET',KEYS[2]) or '0'
if ARGV[1] == '' or current == ARGV[1] then
  redis.call('SET',KEYS[1],ARGV[2],'PX',ARGV[3])
  return 1
end
return 0"#;
const INVALIDATE: &str = r#"
redis.call('DEL',KEYS[1])
redis.call('INCR',KEYS[2])
redis.call('PEXPIRE',KEYS[2],60000)
return 1"#;

pub(crate) struct Store {
    pub client: Client,
    connection: tokio::sync::Mutex<Option<MultiplexedConnection>>,
    // Failed invalidations are retried before reads on this handle. At the limit fail closed.
    dirty: Mutex<Option<HashSet<String>>>,
}
impl Store {
    pub fn new(url: &str) -> Result<Self, Error> {
        let client = Client::open(url).map_err(|_| Error::Config)?;
        Ok(Self {
            client,
            connection: tokio::sync::Mutex::new(None),
            dirty: Mutex::new(Some(HashSet::new())),
        })
    }
    async fn run<T: FromRedisValue>(&self, cmd: &Cmd) -> Result<T, Error> {
        let query = async {
            let mut connection = {
                let mut slot = self.connection.lock().await;
                if let Some(conn) = slot.as_ref() {
                    conn.clone()
                } else {
                    let conn = self
                        .client
                        .get_multiplexed_async_connection()
                        .await
                        .map_err(|_| Error::Unavailable)?;
                    *slot = Some(conn.clone());
                    conn
                }
            };
            cmd.query_async(&mut connection)
                .await
                .map_err(|_| Error::Unavailable)
        };
        let result = timeout(LIMIT, query).await.unwrap_or(Err(Error::Timeout));
        if result.is_err()
            && let Ok(mut slot) = self.connection.try_lock()
        {
            *slot = None;
        }
        result
    }
    pub async fn ping(&self) -> Result<(), Error> {
        self.run::<String>(&driver::cmd("PING")).await.map(|_| ())
    }

    async fn repair(&self, key: &str) -> Result<(), Error> {
        let dirty = self
            .dirty
            .lock()
            .map_err(|_| Error::Unavailable)?
            .as_ref()
            .ok_or(Error::Unavailable)?
            .contains(key);
        if dirty {
            self.invalidate(key).await?;
        }
        Ok(())
    }
    pub async fn read(&self, key: &str) -> Result<(Option<Vec<u8>>, u64), Error> {
        self.repair(key).await?;
        let (data, gen_id): (Option<Vec<u8>>, Option<u64>) = self
            .run(driver::cmd("MGET").arg(key).arg(format!("{key}:v")))
            .await?;
        Ok((data, gen_id.unwrap_or(0)))
    }
    pub async fn write(
        &self,
        key: &str,
        value: &[u8],
        ttl: Duration,
        generation: Option<u64>,
    ) -> Result<(), Error> {
        self.repair(key).await?;
        self.run::<i32>(
            driver::cmd("EVAL")
                .arg(SAVE)
                .arg(2)
                .arg(key)
                .arg(format!("{key}:v"))
                .arg(generation.map(|n| n.to_string()).unwrap_or_default())
                .arg(value)
                .arg(ttl.as_millis() as u64),
        )
        .await?;
        Ok(())
    }
    pub async fn invalidate(&self, key: &str) -> Result<(), Error> {
        {
            let mut state = self.dirty.lock().map_err(|_| Error::Unavailable)?;
            let set = state.as_mut().ok_or(Error::Unavailable)?;
            if set.len() >= 1024 && !set.contains(key) {
                *state = None;
                return Err(Error::Unavailable);
            }
            set.insert(key.to_owned());
        }
        self.run::<i32>(
            driver::cmd("EVAL")
                .arg(INVALIDATE)
                .arg(2)
                .arg(key)
                .arg(format!("{key}:v")),
        )
        .await?;
        if let Some(set) = self.dirty.lock().map_err(|_| Error::Unavailable)?.as_mut() {
            set.remove(key);
        }
        Ok(())
    }
}
