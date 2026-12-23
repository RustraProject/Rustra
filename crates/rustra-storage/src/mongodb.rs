//! MongoDB documents and explicit native indexes. No SQL transaction emulation.
use crate::Error;
pub use ::mongodb as driver;
use driver::{
    Client, Collection, IndexModel,
    bson::{Document, doc},
    options::{ClientOptions, IndexOptions},
};
use std::time::Duration;
const LIMIT: Duration = Duration::from_secs(5);

async fn run<T>(query: impl IntoFuture<Output = driver::error::Result<T>>) -> Result<T, Error> {
    tokio::time::timeout(LIMIT, query.into_future())
        .await
        .map_err(|_| Error::Timeout)?
        .map_err(|e| match *e.kind {
            driver::error::ErrorKind::Write(driver::error::WriteFailure::WriteError(ref w))
                if w.code == 11000 =>
            {
                Error::Conflict
            }
            driver::error::ErrorKind::Command(ref c) if matches!(c.code, 85 | 86 | 11000) => {
                Error::Conflict
            }
            driver::error::ErrorKind::Io(_) | driver::error::ErrorKind::ServerSelection { .. } => {
                Error::Unavailable
            }
            _ => Error::Query,
        })
}

#[derive(Clone)]
pub struct Documents {
    collection: Collection<Document>,
}
impl Documents {
    pub async fn connect(url: &str, database: &str, name: &str) -> Result<Self, Error> {
        if !valid(database) || !valid(name) {
            return Err(Error::Config);
        }
        let mut opts = ClientOptions::parse(url).await.map_err(|_| Error::Config)?;
        opts.server_selection_timeout = Some(Duration::from_secs(3));
        opts.connect_timeout = Some(Duration::from_secs(3));
        opts.max_pool_size = Some(16);
        let client = Client::with_options(opts).map_err(|_| Error::Config)?;
        let store = Self {
            collection: client.database(database).collection(name),
        };
        store.ready().await?;
        Ok(store)
    }
    pub fn collection(&self) -> &Collection<Document> {
        &self.collection
    }
    pub async fn ready(&self) -> Result<(), Error> {
        run(self
            .collection
            .client()
            .database("admin")
            .run_command(doc! {"ping":1}))
        .await?;
        Ok(())
    }
    pub async fn index(
        &self,
        field: &str,
        unique: bool,
        ttl: Option<Duration>,
    ) -> Result<(), Error> {
        if !valid(field)
            || ttl.is_some_and(|v| v.subsec_nanos() != 0 || v.as_secs() > i32::MAX as u64)
            || (unique && ttl.is_some())
        {
            return Err(Error::Config);
        }
        let options = IndexOptions::builder()
            .unique(unique)
            .expire_after(ttl)
            .build();
        let model = IndexModel::builder()
            .keys(doc! {(field):1})
            .options(options)
            .build();
        run(self.collection.create_index(model)).await?;
        Ok(())
    }
    pub async fn insert(&self, document: Document) -> Result<driver::bson::Bson, Error> {
        Ok(run(self.collection.insert_one(document)).await?.inserted_id)
    }
    pub async fn find(&self, filter: Document) -> Result<Option<Document>, Error> {
        run(self.collection.find_one(filter)).await
    }
    pub async fn delete(&self, filter: Document) -> Result<bool, Error> {
        Ok(run(self.collection.delete_one(filter)).await?.deleted_count != 0)
    }
}
fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() < 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}
