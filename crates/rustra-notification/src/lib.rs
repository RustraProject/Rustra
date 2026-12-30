//! Transactional notifications using the P13 outbox. SMTP is at-least-once.
use rustra_events::{Error, Event, Publisher, valid_name};
use rustra_i18n::Catalog;
use rustra_mail::Sink;
use rustra_outbox::Store;
use rustra_sqlx::{DataError, Tx};
use serde::{Deserialize, Serialize};

const TOPIC: &str = "rustra.notification.email";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Notice {
    pub to: String,
    pub locale: String,
    pub subject_key: String,
    pub body_key: String,
}
impl Notice {
    fn validate(&self) -> Result<(), Error> {
        if self.to.len() > 254
            || !self.to.contains('@')
            || self.to.chars().any(|c| c.is_whitespace() || c.is_control())
            || !valid_name(&self.locale)
            || !valid_name(&self.subject_key)
            || !valid_name(&self.body_key)
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
    /// Use a dedicated outbox queue. The caller owns the business transaction.
    pub async fn enqueue(
        &self,
        queue: &Store,
        tx: &mut Tx<'_>,
        correlation: &str,
    ) -> Result<(), DataError> {
        self.validate().map_err(|_| DataError::InvalidInput)?;
        let event = Event::new(TOPIC, 1, correlation, self).map_err(|_| DataError::InvalidInput)?;
        queue.enqueue(tx, &event).await
    }
}

pub struct Delivery {
    pub sink: Sink,
    pub catalog: Catalog,
}
#[async_trait::async_trait]
impl Publisher for Delivery {
    async fn publish(&mut self, body: &[u8]) -> Result<(), Error> {
        let notice: Notice = Event::decode(body)?.read(TOPIC, 1)?;
        notice.validate()?;
        let subject = self.catalog.text(&notice.locale, &notice.subject_key);
        let text = self.catalog.text(&notice.locale, &notice.body_key);
        self.sink
            .send(&notice.to, subject, text)
            .await
            .map_err(|error| match error {
                rustra_mail::Error::Invalid => Error::Invalid,
                rustra_mail::Error::Unavailable => Error::Unavailable,
            })
    }
}
