use super::Result;
use rustra::files::{Error, Files, S3};
use std::env;
use tokio::io::AsyncWriteExt;

const LIMIT: u64 = 8 * 1024 * 1024 + 31;
const KEY: &str = "documents/report.bin";

fn bucket() -> Result<S3> {
    Ok(S3::new(
        &format!("http://127.0.0.1:{}", env::var("RUSTRA_S3_PORT")?),
        "rustra-integration",
        "us-east-1",
        &env::var("MINIO_ROOT_USER")?,
        &env::var("MINIO_ROOT_PASSWORD")?,
    )?)
}
async fn roundtrip(files: Files, small: Files) -> Result {
    let bytes: Vec<u8> = (0..LIMIT).map(|i| (i % 251) as u8).collect();
    assert_eq!(files.put(KEY, &bytes[..]).await?, LIMIT);
    for invalid in ["../escape", "a/../../outside", "/tmp/x", r"C:\file", "a//b"] {
        assert_eq!(files.put(invalid, &b"x"[..]).await, Err(Error::Invalid));
        assert_eq!(
            files.get(invalid, tokio::io::sink()).await,
            Err(Error::Invalid)
        );
    }
    assert_eq!(small.get(KEY, tokio::io::sink()).await, Err(Error::Limit));
    assert_eq!(small.put(KEY, &bytes[..]).await, Err(Error::Limit));
    let (mut writer, reader) = tokio::io::duplex(8192);
    // Keep the input open after crossing a buffer boundary and drop the upload.
    tokio::select! {
        result=files.put(KEY,reader)=>panic!("premature upload completion {result:?}"),
        result=writer.write_all(&bytes[..131072])=>result?,
    }
    let mut out = Vec::new();
    assert_eq!(files.get(KEY, &mut out).await?, LIMIT);
    assert!(out == bytes, "stream differed after cancelled overwrite");
    files.put("empty", &b""[..]).await?;
    assert_eq!(files.get("empty", tokio::io::sink()).await?, 0);
    Ok(())
}
pub async fn check() -> Result {
    let dir = tempfile::tempdir()?;
    roundtrip(
        Files::local(dir.path(), LIMIT)?,
        Files::local(dir.path(), 8192)?,
    )
    .await?;
    assert_eq!(std::fs::read_dir(dir.path())?.count(), 2);
    let s3 = bucket()?;
    s3.create_bucket().await?;
    roundtrip(Files::s3(s3, LIMIT)?, Files::s3(bucket()?, 8192)?).await?;
    println!(
        "local and MinIO {LIMIT} bytes, empty object, traversal, limits and cancellation passed"
    );
    Ok(())
}
