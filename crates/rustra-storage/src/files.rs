//! Bounded file transfers. Local keys are encoded as a single leaf under a
//! trusted private root. No input segment becomes an OS path component.
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;
use tokio::{
    fs::File,
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
};

#[cfg(feature = "s3")]
mod s3;
#[cfg(feature = "s3")]
pub use s3::S3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("invalid object key or file store configuration")]
    Invalid,
    #[error("file size limit exceeded")]
    Limit,
    #[error("file store unavailable or transfer interrupted")]
    Unavailable,
}
impl From<std::io::Error> for Error {
    fn from(_: std::io::Error) -> Self {
        Self::Unavailable
    }
}
enum Backend {
    Local(PathBuf),
    #[cfg(feature = "s3")]
    Remote(Box<S3>),
}
pub struct Files {
    backend: Backend,
    limit: u64,
}

fn check_key(key: &str) -> Result<(), Error> {
    if key.len() > 120
        || key.split('/').any(|p| {
            p.is_empty()
                || p == "."
                || p == ".."
                || !p
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        })
    {
        return Err(Error::Invalid);
    }
    Ok(())
}
fn path(root: &Path, key: &str) -> PathBuf {
    use std::fmt::Write;
    let mut name = String::from("r-");
    for b in key.bytes() {
        write!(name, "{b:02x}").expect("write to string");
    }
    root.join(name)
}

async fn copy(
    mut from: impl AsyncRead + Unpin,
    mut to: impl AsyncWrite + Unpin,
    limit: u64,
) -> Result<u64, Error> {
    let mut buf = vec![0; 64 * 1024];
    let mut size = 0;
    loop {
        let n = from.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        size += n as u64;
        if size > limit {
            return Err(Error::Limit);
        }
        to.write_all(&buf[..n]).await?;
    }
    to.flush().await?;
    Ok(size)
}

impl Files {
    fn new(backend: Backend, limit: u64) -> Result<Self, Error> {
        if !(1..=5 * 1024 * 1024 * 1024).contains(&limit) {
            return Err(Error::Invalid);
        }
        Ok(Self { backend, limit })
    }
    /// The caller provisions and protects the root against untrusted writers.
    pub fn local(root: impl AsRef<Path>, limit: u64) -> Result<Self, Error> {
        let root = root.as_ref().canonicalize()?;
        if !root.is_dir() {
            return Err(Error::Invalid);
        }
        Self::new(Backend::Local(root), limit)
    }
    #[cfg(feature = "s3")]
    pub fn s3(bucket: S3, limit: u64) -> Result<Self, Error> {
        Self::new(Backend::Remote(Box::new(bucket)), limit)
    }
    /// Validate and stage the stream before publishing. Cancellation while
    /// reading cannot change an existing object or leave a partial object.
    pub async fn put(&self, key: &str, from: impl AsyncRead + Unpin) -> Result<u64, Error> {
        check_key(key)?;
        let tmp = match &self.backend {
            Backend::Local(root) => NamedTempFile::new_in(root)?,
            #[cfg(feature = "s3")]
            Backend::Remote(_) => NamedTempFile::new()?,
        };
        let (file, tmp) = tmp.into_parts();
        let mut file = File::from_std(file);
        let size = copy(from, &mut file, self.limit).await?;
        match &self.backend {
            Backend::Local(root) => {
                file.sync_data().await?;
                drop(file);
                tmp.persist(path(root, key))
                    .map_err(|_| Error::Unavailable)?;
            }
            #[cfg(feature = "s3")]
            Backend::Remote(s3) => {
                use tokio::io::AsyncSeekExt;
                file.rewind().await?;
                s3.put(key, file, size).await?;
            }
        }
        Ok(size)
    }

    pub async fn get(&self, key: &str, to: impl AsyncWrite + Unpin) -> Result<u64, Error> {
        check_key(key)?;
        match &self.backend {
            Backend::Local(root) => {
                let mut options = tokio::fs::OpenOptions::new();
                options.read(true);
                #[cfg(unix)]
                options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
                #[cfg(windows)]
                options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
                let file = options.open(path(root, key)).await?;
                let meta = file.metadata().await?;
                if !meta.is_file() {
                    return Err(Error::Invalid);
                }
                if meta.len() > self.limit {
                    return Err(Error::Limit);
                }
                let n = copy(file, to, self.limit).await?;
                if n != meta.len() {
                    return Err(Error::Unavailable);
                }
                Ok(n)
            }
            #[cfg(feature = "s3")]
            Backend::Remote(s3) => s3.get(key, to, self.limit).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_ambiguous_names() {
        for key in [
            "",
            "a/..",
            "/etc/hosts",
            "../outside",
            "a/b/./c",
            "C:/bad",
            r"a\b",
            "a//b",
            "%2e%2e/x",
            "x\0",
        ] {
            assert_eq!(check_key(key), Err(Error::Invalid));
        }
    }
    #[tokio::test]
    async fn staged_writes_and_size_limits() {
        let dir = tempfile::tempdir().unwrap();
        let files = Files::local(dir.path(), 4).unwrap();
        files.put("a/file", &b"test"[..]).await.unwrap();
        assert_eq!(files.put("a/file", &b"large"[..]).await, Err(Error::Limit));
        let mut out = Vec::new();
        files.get("a/file", &mut out).await.unwrap();
        assert_eq!(&out, b"test");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn never_follow_leaf_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let outside = NamedTempFile::new().unwrap();
        std::os::unix::fs::symlink(outside.path(), path(dir.path(), "link")).unwrap();
        let files = Files::local(dir.path(), 4).unwrap();
        assert!(files.get("link", tokio::io::sink()).await.is_err());
    }
}
