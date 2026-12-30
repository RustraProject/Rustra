//! Plain-text mail restricted to an SMTP sink on IPv4 loopback.
use lettre::{
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
    message::{Mailbox, header::ContentType},
};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("invalid local mail configuration or message")]
    Invalid,
    #[error("local mail sink unavailable")]
    Unavailable,
}

fn address(raw: &str) -> Result<Mailbox, Error> {
    if raw.len() > 254 || raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(Error::Invalid);
    }
    Ok(Mailbox::new(None, raw.parse().map_err(|_| Error::Invalid)?))
}

#[derive(Clone)]
pub struct Sink {
    smtp: AsyncSmtpTransport<Tokio1Executor>,
    sender: Mailbox,
}
impl Sink {
    pub fn local(port: u16, from: &str) -> Result<Self, Error> {
        if port == 0 {
            return Err(Error::Invalid);
        }
        let smtp = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous("127.0.0.1")
            .port(port)
            .timeout(Some(Duration::from_secs(3)))
            .build();
        Ok(Self {
            smtp,
            sender: address(from)?,
        })
    }
    fn message(&self, to: &str, subject: &str, body: &str) -> Result<Message, Error> {
        if subject.trim().is_empty()
            || subject.len() > 256
            || subject.chars().any(char::is_control)
            || body.is_empty()
            || body.len() > 128 * 1024
            || body.contains('\0')
        {
            return Err(Error::Invalid);
        }
        Message::builder()
            .from(self.sender.clone())
            .to(address(to)?)
            .subject(subject)
            .header(ContentType::TEXT_PLAIN)
            .body(body.to_owned())
            .map_err(|_| Error::Invalid)
    }
    pub async fn send(&self, to: &str, subject: &str, body: &str) -> Result<(), Error> {
        let message = self.message(to, subject, body)?;
        tokio::time::timeout(Duration::from_secs(5), self.smtp.send(message))
            .await
            .map_err(|_| Error::Unavailable)?
            .map_err(|_| Error::Unavailable)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_invalid_envelopes_and_header_injection() {
        assert!(Sink::local(0, "dev@example.test").is_err());
        assert!(Sink::local(1025, "bad address").is_err());
        let sink = Sink::local(1025, "dev@example.test").unwrap();
        for (to, subject) in [
            ("bad", "hi"),
            ("a@example.test", "hello\r\nBcc: other@example.test"),
            ("a@example.test\n", "hi"),
        ] {
            assert!(sink.message(to, subject, "test").is_err());
        }
    }
}
