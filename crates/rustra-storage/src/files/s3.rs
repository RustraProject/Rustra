use super::Error;
use reqwest::{Body, Client, RequestBuilder, Response, Url, redirect::Policy};
use rusty_s3::{Bucket, Credentials, S3Action, UrlStyle};
use std::time::Duration;
use tokio::{
    fs::File,
    io::{AsyncWrite, AsyncWriteExt},
};
use tokio_util::io::ReaderStream;

const TTL: Duration = Duration::from_secs(300);

/// Path-style S3 with a fixed endpoint. Never expose presigned URLs in errors.
pub struct S3 {
    client: Client,
    bucket: Bucket,
    credentials: Credentials,
}
impl S3 {
    pub fn new(
        endpoint: &str,
        bucket: &str,
        region: &str,
        access: &str,
        secret: &str,
    ) -> Result<Self, Error> {
        let url = Url::parse(endpoint).map_err(|_| Error::Invalid)?;
        let local = url.scheme() == "http" && matches!(url.host_str(), Some("127.0.0.1" | "[::1]"));
        if (!local && url.scheme() != "https")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.path() != "/"
            || !(3..=63).contains(&bucket.len())
            || bucket.contains("..")
            || !bucket
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b".-".contains(&c))
            || region.is_empty()
            || access.is_empty()
            || secret.is_empty()
        {
            return Err(Error::Invalid);
        }
        let bucket = Bucket::new(url, UrlStyle::Path, bucket.to_owned(), region.to_owned())
            .map_err(|_| Error::Invalid)?;
        let client = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(TTL)
            .build()
            .map_err(|_| Error::Invalid)?;
        Ok(Self {
            client,
            bucket,
            credentials: Credentials::new(access, secret),
        })
    }
    /// Explicit provisioning for compatible stores accepting an empty create request.
    pub async fn create_bucket(&self) -> Result<(), Error> {
        let url = self.bucket.create_bucket(&self.credentials).sign(TTL);
        send(self.client.put(url)).await?;
        Ok(())
    }
    pub(super) async fn put(&self, key: &str, file: File, size: u64) -> Result<(), Error> {
        let url = self
            .bucket
            .put_object(Some(&self.credentials), key)
            .sign(TTL);
        let body = Body::wrap_stream(ReaderStream::with_capacity(file, 64 * 1024));
        send(
            self.client
                .put(url)
                .header(reqwest::header::CONTENT_LENGTH, size)
                .body(body),
        )
        .await?;
        Ok(())
    }
    pub(super) async fn get(
        &self,
        key: &str,
        mut out: impl AsyncWrite + Unpin,
        limit: u64,
    ) -> Result<u64, Error> {
        let url = self
            .bucket
            .get_object(Some(&self.credentials), key)
            .sign(TTL);
        let mut response = send(self.client.get(url)).await?;
        let expected = response.content_length();
        if expected.is_some_and(|n| n > limit) {
            return Err(Error::Limit);
        }
        let mut size = 0;
        while let Some(bytes) = response.chunk().await.map_err(|_| Error::Unavailable)? {
            size += bytes.len() as u64;
            if size > limit {
                return Err(Error::Limit);
            }
            out.write_all(&bytes).await?;
        }
        if expected.is_some_and(|n| n != size) {
            return Err(Error::Unavailable);
        }
        out.flush().await?;
        Ok(size)
    }
}
async fn send(req: RequestBuilder) -> Result<Response, Error> {
    let res = req.send().await.map_err(|_| Error::Unavailable)?;
    if !res.status().is_success() {
        return Err(Error::Unavailable);
    }
    Ok(res)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restrict_transport() {
        for endpoint in [
            "http://remote.test",
            "https://u@store.test",
            "https://store.test/path",
        ] {
            assert!(S3::new(endpoint, "files", "us-east-1", "fixture", "fixture").is_err());
        }
    }
}
