//! Run via tools/storage.py with isolated, disposable services only.
mod caching;
mod sql;
use rustra::{
    StorageError,
    mongodb::{
        Documents,
        driver::bson::{DateTime, doc},
    },
    search::{Index, Record},
};
use std::{env, time::Duration};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

async fn mongo(url: &str) -> Result {
    let db = Documents::connect(url, "catalog", "products").await?;
    db.index("sku", true, None).await?;
    db.index("sku", true, None).await?;
    db.index("expires", false, Some(Duration::from_secs(3600)))
        .await?;
    let names = db.collection().list_index_names().await?;
    assert!(names.iter().any(|k| k == "expires_1"));
    assert!(db.find(doc! {"sku":"t1"}).await?.is_none());
    let id = db
        .insert(doc! {"sku":"t1","category":{"name":"books"},"expires":DateTime::now()})
        .await?;
    assert_eq!(
        db.insert(doc! {"sku":"t1"}).await,
        Err(StorageError::Conflict)
    );
    let row = db
        .find(doc! {"category.name":"books"})
        .await?
        .ok_or("missing MongoDB record")?;
    assert_eq!(row.get("_id"), Some(&id));
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..10 {
        let d = db.clone();
        tasks.spawn(async move { d.find(doc! {"sku":"t1"}).await });
    }
    while let Some(task) = tasks.join_next().await {
        assert!(task??.is_some());
    }
    assert!(db.delete(doc! {"_id":id}).await?);
    assert!(!db.delete(doc! {"sku":"t1"}).await?);
    println!(
        "MongoDB unique and TTL indexes, nested documents, conflicting and concurrent operations passed"
    );
    Ok(())
}

async fn search(url: &str) -> Result {
    let index = Index::new(url, "rustra-catalog-v1")?;
    index.ensure().await?;
    index.ensure().await?;
    let mut tasks = tokio::task::JoinSet::new();
    for i in 0..6 {
        let idx = index.clone();
        tasks.spawn(async move {
            idx.put(&Record {
                id: format!("item-{i}"),
                text: if i < 5 { "blue chair" } else { "orange desk" }.into(),
                fields: serde_json::json!({"position":i}),
            })
            .await
        });
    }
    while let Some(task) = tasks.join_next().await {
        task??;
    }
    let mut ids = Vec::new();
    for offset in [0, 2, 4] {
        let page = index.page("chair", offset, 2).await?;
        assert_eq!(page.total, 5);
        ids.extend(page.hits.into_iter().map(|h| h.id));
    }
    assert_eq!(ids, ["item-0", "item-1", "item-2", "item-3", "item-4"]);
    assert_eq!(index.page("absent", 0, 10).await?.total, 0);
    assert!(index.delete("item-1").await?);
    assert!(!index.delete("item-1").await?);
    assert_eq!(index.page("chair", 0, 10).await?.total, 4);
    println!(
        "OpenSearch mapping, concurrent writes, three ordered pages, empty search and delete passed"
    );
    Ok(())
}

#[tokio::main]
async fn main() -> Result {
    let mode = env::args().nth(1).ok_or("provide engine name")?;
    if mode == "sqlite" {
        return sql::sqlite().await;
    }
    let url = env::var("RUSTRA_TEST_ENGINE_URL")?;
    match mode.as_str() {
        "mysql" => sql::mysql(&url).await,
        "mongodb" => mongo(&url).await,
        "search" => search(&url).await,
        "redis" => caching::run(&url).await,
        _ => Err("unknown engine".into()),
    }
}
