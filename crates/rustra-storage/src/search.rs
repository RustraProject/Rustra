//! OpenSearch text index. IDs are keyword tie-breakers for deterministic pagination.
use crate::Error;
pub use reqwest;
use reqwest::{Client, StatusCode, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Record {
    pub id: String,
    pub text: String,
    pub fields: Value,
}
#[derive(Debug)]
pub struct Page {
    pub total: u64,
    pub hits: Vec<Record>,
}
#[derive(Clone)]
pub struct Index {
    client: Client,
    base: String,
    name: String,
}

fn id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}
fn transport(e: reqwest::Error) -> Error {
    if e.is_timeout() {
        Error::Timeout
    } else {
        Error::Unavailable
    }
}
impl Index {
    pub fn new(url: &str, name: &str) -> Result<Self, Error> {
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(8))
            .build()
            .map_err(|_| Error::Config)?;
        Self::with_client(url, name, client)
    }
    /// Supply a preconfigured client for TLS or authorization headers.
    pub fn with_client(url: &str, name: &str, client: Client) -> Result<Self, Error> {
        let url = Url::parse(url).map_err(|_| Error::Config)?;
        if !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.host().is_none()
            || !id(name)
            || name.starts_with(['_', '-'])
            || name.bytes().any(|b| b.is_ascii_uppercase())
        {
            return Err(Error::Config);
        }
        Ok(Self {
            client,
            base: format!("{}/{name}", url.as_str().trim_end_matches('/')),
            name: name.into(),
        })
    }
    pub fn client(&self) -> &Client {
        &self.client
    }
    pub fn url(&self) -> &str {
        &self.base
    }
    async fn request(&self, req: reqwest::RequestBuilder) -> Result<Value, Error> {
        let mut res = req
            .timeout(Duration::from_secs(8))
            .send()
            .await
            .map_err(transport)?;
        if res.status() == StatusCode::NOT_FOUND {
            return Ok(Value::Null);
        }
        if res.status().is_server_error() {
            return Err(Error::Unavailable);
        }
        let status = res.status();
        let mut bytes = Vec::new();
        while let Some(chunk) = res.chunk().await.map_err(transport)? {
            if bytes.len() + chunk.len() > 8 * 1024 * 1024 {
                return Err(Error::Query);
            }
            bytes.extend_from_slice(&chunk);
        }
        let doc: Value = serde_json::from_slice(&bytes).map_err(|_| Error::Query)?;
        if status.is_success() {
            return Ok(doc);
        }
        if doc["error"]["type"] == "resource_already_exists_exception" {
            return Err(Error::Conflict);
        }
        Err(Error::Query)
    }
    /// Create a new index or verify the existing mapping. Never replace an incompatible index.
    pub async fn ensure(&self) -> Result<(), Error> {
        let schema = json!({"mappings":{"dynamic":"strict","properties":{
            "id":{"type":"keyword"},"text":{"type":"text"},"fields":{"type":"object","enabled":false}
        }}});
        match self
            .request(self.client.put(&self.base).json(&schema))
            .await
        {
            Ok(_) | Err(Error::Conflict) => (),
            Err(error) => return Err(error),
        }
        let mapping = self
            .request(self.client.get(format!("{}/_mapping", self.base)))
            .await?;
        let root = &mapping[&self.name]["mappings"];
        if root["dynamic"] != "strict"
            || root["properties"]["id"]["type"] != "keyword"
            || root["properties"]["text"]["type"] != "text"
            || root["properties"]["fields"]["enabled"] != false
        {
            return Err(Error::Conflict);
        }
        Ok(())
    }
    pub async fn put(&self, record: &Record) -> Result<(), Error> {
        if !id(&record.id) || !record.fields.is_object() || record.text.len() > 65536 {
            return Err(Error::Config);
        }
        let url = format!("{}/_doc/{}?refresh=wait_for", self.base, record.id);
        let doc = self.request(self.client.put(url).json(record)).await?;
        if doc["_id"] != record.id {
            return Err(Error::Query);
        }
        Ok(())
    }
    pub async fn delete(&self, key: &str) -> Result<bool, Error> {
        if !id(key) {
            return Err(Error::Config);
        }
        let url = format!("{}/_doc/{key}?refresh=wait_for", self.base);
        Ok(self.request(self.client.delete(url)).await?["result"] == "deleted")
    }
    pub async fn page(&self, term: &str, offset: usize, limit: usize) -> Result<Page, Error> {
        if !(1..=100).contains(&limit)
            || offset > 10000 - limit
            || term.trim().is_empty()
            || term.len() > 1024
        {
            return Err(Error::Config);
        }
        let q = json!({"from":offset,"size":limit,"track_total_hits":true,"query":{"match":{"text":term}},
            "sort":[{"_score":"desc"},{"id":"asc"}]});
        let response = self
            .request(self.client.post(format!("{}/_search", self.base)).json(&q))
            .await?;
        if response["timed_out"] != false || response["_shards"]["failed"] != 0 {
            return Err(Error::Unavailable);
        }
        let hits = &response["hits"];
        let total = hits["total"]["value"].as_u64().ok_or(Error::Query)?;
        let hits = hits["hits"]
            .as_array()
            .ok_or(Error::Query)?
            .iter()
            .map(|hit| serde_json::from_value(hit["_source"].clone()).map_err(|_| Error::Query))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Page { total, hits })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn invalid_index_or_page_stops_before_transport() {
        for name in ["", "Catalog", "_all", "foo/bar", "../delete", "a,b", "*"] {
            assert!(Index::new("http://127.0.0.1:9200", name).is_err());
        }
        let search = Index::new("http://127.0.0.1:9200", "catalog").unwrap();
        for (off, size) in [(0, 0), (0, 101), (usize::MAX, 1), (9999, 2)] {
            assert!(matches!(
                search.page("rust", off, size).await,
                Err(Error::Config)
            ));
        }
        assert_eq!(search.delete("../bad").await, Err(Error::Config));
    }
}
