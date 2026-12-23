use super::{SUB, Store};
use rustra::events::{Consumer, Error, Publisher, async_trait};
use std::{env, io::Write};

pub trait Port: Consumer + Publisher {}
impl<T: Consumer + Publisher> Port for T {}

pub async fn open(store: &Store) -> Result<Box<dyn Port>, Error> {
    let endpoint = env::var("RUSTRA_TEST_BROKER").map_err(|_| Error::Invalid)?;
    match env::var("RUSTRA_TEST_TRANSPORT").as_deref() {
        Ok("nats") => Ok(Box::new(
            rustra::nats::JetStream::connect(&endpoint, "ORDERS", "orders.created", SUB).await?,
        )),
        Ok("rabbitmq") => {
            use rustra::rabbitmq::{Rabbit, driver::connection::OpenConnectionArguments};
            let port = endpoint.parse().map_err(|_| Error::Invalid)?;
            let secret = env::var("RUSTRA_TEST_PASSWORD").map_err(|_| Error::Invalid)?;
            let options = OpenConnectionArguments::new("127.0.0.1", port, "orders", &secret);
            Ok(Box::new(Rabbit::connect(&options, "orders.created").await?))
        }
        Ok("kafka") => Ok(Box::new(
            rustra::kafka::Partition::connect(
                vec![endpoint],
                "orders.created",
                0,
                store.offset(SUB, 0)?,
            )
            .await?,
        )),
        _ => Err(Error::Invalid),
    }
}

/// Open a fresh transport for each attempt, including the first after an outage.
pub struct Relay<'a> {
    pub store: &'a Store,
    pub crash: bool,
}
#[async_trait]
impl Publisher for Relay<'_> {
    async fn publish(&mut self, body: &[u8]) -> Result<(), Error> {
        open(self.store).await?.publish(body).await?;
        if self.crash {
            println!("CONFIRMED");
            std::io::stdout().flush().map_err(|_| Error::Unavailable)?;
            std::future::pending::<()>().await;
        }
        Ok(())
    }
}
