//! An object storage target: S3-compatible services (Amazon S3, Backblaze
//! B2, Wasabi, OVH, Scaleway, Google Cloud Storage in S3 mode, MinIO…).
//!
//! Files up to [`PART_SIZE`] are sent in one request; larger ones in parts
//! of that size, two in flight at most (memory stays bounded), the upload
//! aborted on any failure so that no half file is left.

use crate::target::{BODY_QUEUE, Body, RemoteEntry, Target, TargetError};
use bytes::{Bytes, BytesMut};
use futures::future::BoxFuture;
use futures::{FutureExt as _, StreamExt as _};
use object_store::aws::AmazonS3Builder;
use object_store::path::Path as ObjectPath;
use object_store::{ObjectStore, ObjectStoreExt as _, PutPayload, WriteMultipart};
use std::sync::Arc;

/// Size of the parts of a multipart upload.
pub const PART_SIZE: usize = 10 * 1024 * 1024;
const PARTS_IN_FLIGHT: usize = 2;

/// Where an S3-compatible bucket is and how to reach it.
#[derive(Clone, Debug)]
pub struct S3Settings {
    /// Endpoint of an S3-compatible service; `None` for Amazon S3.
    pub endpoint: Option<String>,
    /// Region.
    pub region: String,
    /// Bucket.
    pub bucket: String,
    /// Key prefix (no leading or trailing `/`), may be empty.
    pub prefix: String,
    /// Access key identifier.
    pub access_key_id: String,
    /// Secret access key (hidden by its `Debug`).
    pub secret_access_key: rustnvr_core::Secret,
}

/// An object storage written to, under a key prefix.
pub struct ObjectTarget {
    store: Arc<dyn ObjectStore>,
    prefix: String,
    offsite: bool,
    label: String,
}

impl std::fmt::Debug for ObjectTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ObjectTarget")
            .field("target", &self.label)
            .finish_non_exhaustive()
    }
}

fn store_error(e: &object_store::Error) -> TargetError {
    match e {
        object_store::Error::NotFound { path, .. } => TargetError::not_found(path),
        e => TargetError::other(format!("stockage objet : {e}")),
    }
}

impl ObjectTarget {
    /// `store` under `prefix`.
    pub fn new(store: Arc<dyn ObjectStore>, prefix: String, offsite: bool) -> Self {
        let prefix = prefix.trim_matches('/').to_owned();
        let label = format!("stockage {prefix}");
        Self {
            store,
            prefix,
            offsite,
            label,
        }
    }

    /// An S3-compatible bucket.
    pub fn s3(s: &S3Settings) -> Result<Self, TargetError> {
        let mut builder = AmazonS3Builder::new()
            .with_region(&s.region)
            .with_bucket_name(&s.bucket)
            .with_access_key_id(&s.access_key_id)
            .with_secret_access_key(s.secret_access_key.expose());
        if let Some(endpoint) = &s.endpoint {
            builder = builder
                .with_endpoint(endpoint)
                // Plain HTTP only when the endpoint says so (local MinIO…).
                .with_allow_http(endpoint.starts_with("http://"));
        }
        let store = builder
            .build()
            .map_err(|e| TargetError::other(format!("S3 : {e}")))?;
        let mut t = Self::new(Arc::new(store), s.prefix.clone(), true);
        let host = s
            .endpoint
            .as_deref()
            .and_then(url_host)
            .unwrap_or_else(|| "Amazon S3".to_owned());
        t.label = if t.prefix.is_empty() {
            format!("S3 {} ({host})", s.bucket)
        } else {
            format!("S3 {}/{} ({host})", s.bucket, t.prefix)
        };
        Ok(t)
    }

    fn key(&self, path: &str) -> String {
        if self.prefix.is_empty() {
            path.to_owned()
        } else {
            format!("{}/{path}", self.prefix)
        }
    }

    fn location(&self, path: &str) -> Result<ObjectPath, TargetError> {
        crate::target::check_path(path)?;
        ObjectPath::parse(self.key(path)).map_err(|e| TargetError::other(e.to_string()))
    }

    async fn put_body(&self, path: &str, mut body: Body) -> Result<u64, TargetError> {
        let location = self.location(path)?;
        let mut first = BytesMut::new();
        let mut total = 0u64;
        // Small files: one request.
        loop {
            match body.recv().await {
                Some(Ok(piece)) => {
                    total += piece.len() as u64;
                    first.extend_from_slice(&piece);
                    if first.len() > PART_SIZE {
                        break;
                    }
                }
                Some(Err(e)) => return Err(crate::folder::body_error(&e)),
                None => {
                    self.store
                        .put(&location, PutPayload::from(first.freeze()))
                        .await
                        .map_err(|e| store_error(&e))?;
                    return Ok(total);
                }
            }
        }
        let upload = self
            .store
            .put_multipart(&location)
            .await
            .map_err(|e| store_error(&e))?;
        let mut writer = WriteMultipart::new_with_chunk_size(upload, PART_SIZE);
        writer.write(&first);
        drop(first);
        loop {
            if let Err(e) = writer.wait_for_capacity(PARTS_IN_FLIGHT).await {
                let _ = writer.abort().await;
                return Err(store_error(&e));
            }
            match body.recv().await {
                Some(Ok(piece)) => {
                    total += piece.len() as u64;
                    writer.write(&piece);
                }
                Some(Err(e)) => {
                    let _ = writer.abort().await;
                    return Err(crate::folder::body_error(&e));
                }
                None => break,
            }
        }
        writer.finish().await.map_err(|e| store_error(&e))?;
        Ok(total)
    }
}

/// `host[:port]` of an URL (never its path or query).
fn url_host(url: &str) -> Option<String> {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next()?;
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    (!host.is_empty()).then(|| host.to_owned())
}

impl Target for ObjectTarget {
    fn list(&self, prefix: &str) -> BoxFuture<'_, Result<Vec<RemoteEntry>, TargetError>> {
        let prefix = prefix.to_owned();
        async move {
            // Listed from the folder the prefix names, then filtered.
            let dir = prefix.rsplit_once('/').map_or("", |(d, _)| d);
            let key = self.key(dir);
            let key = key.trim_matches('/');
            let from = if key.is_empty() {
                None
            } else {
                Some(ObjectPath::parse(key).map_err(|e| TargetError::other(e.to_string()))?)
            };
            let mut stream = self.store.list(from.as_ref());
            let mut out = Vec::new();
            let strip = if self.prefix.is_empty() {
                String::new()
            } else {
                format!("{}/", self.prefix)
            };
            while let Some(meta) = stream.next().await {
                let meta = meta.map_err(|e| store_error(&e))?;
                let full = meta.location.to_string();
                let Some(rel) = full.strip_prefix(&strip) else {
                    continue;
                };
                if rel.starts_with(&prefix) {
                    out.push(RemoteEntry {
                        path: rel.to_owned(),
                        bytes: meta.size,
                    });
                }
            }
            out.sort_by(|a, b| a.path.cmp(&b.path));
            Ok(out)
        }
        .boxed()
    }

    fn put(&self, path: &str, body: Body) -> BoxFuture<'_, Result<u64, TargetError>> {
        let path = path.to_owned();
        async move { self.put_body(&path, body).await }.boxed()
    }

    fn get(&self, path: &str) -> BoxFuture<'_, Result<Body, TargetError>> {
        let path = path.to_owned();
        async move {
            let location = self.location(&path)?;
            let got = self
                .store
                .get(&location)
                .await
                .map_err(|e| store_error(&e))?;
            let mut stream = got.into_stream();
            let (tx, rx) = tokio::sync::mpsc::channel(BODY_QUEUE);
            tokio::spawn(async move {
                while let Some(piece) = stream.next().await {
                    let piece: Result<Bytes, std::io::Error> = piece.map_err(std::io::Error::other);
                    let stop = piece.is_err();
                    if tx.send(piece).await.is_err() || stop {
                        return;
                    }
                }
            });
            Ok(rx)
        }
        .boxed()
    }

    fn delete(&self, path: &str) -> BoxFuture<'_, Result<(), TargetError>> {
        let path = path.to_owned();
        async move {
            let location = self.location(&path)?;
            match self.store.delete(&location).await {
                Ok(()) => Ok(()),
                Err(object_store::Error::NotFound { .. }) => Ok(()),
                Err(e) => Err(store_error(&e)),
            }
        }
        .boxed()
    }

    fn free_bytes(&self) -> BoxFuture<'_, Option<u64>> {
        async { None }.boxed()
    }

    fn describe(&self) -> String {
        self.label.clone()
    }

    fn offsite(&self) -> bool {
        self.offsite
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::TargetErrorKind;
    use crate::target::{body_from_bytes, read_body};
    use object_store::memory::InMemory;

    #[tokio::test]
    async fn object_target_small_and_multipart_roundtrip() {
        let t = ObjectTarget::new(Arc::new(InMemory::new()), "seau/rustnvr".to_owned(), true);
        let small = Bytes::from_static(b"abc");
        let big: Bytes = (0..25 * 1024 * 1024)
            .map(|i| (i % 253) as u8)
            .collect::<Vec<u8>>()
            .into();
        assert_eq!(
            t.put("maison/a.mp4", body_from_bytes(small.clone()))
                .await
                .expect("put"),
            3
        );
        assert_eq!(
            t.put("maison/v/b.mp4", body_from_bytes(big.clone()))
                .await
                .expect("put"),
            big.len() as u64
        );
        let mut listed = t.list("maison/").await.expect("list");
        listed.sort_by(|a, b| a.path.cmp(&b.path));
        assert_eq!(
            listed,
            vec![
                RemoteEntry {
                    path: "maison/a.mp4".to_owned(),
                    bytes: 3
                },
                RemoteEntry {
                    path: "maison/v/b.mp4".to_owned(),
                    bytes: big.len() as u64
                },
            ]
        );
        assert!(t.list("autre/").await.expect("list").is_empty());
        assert_eq!(
            read_body(t.get("maison/v/b.mp4").await.expect("get"))
                .await
                .expect("read"),
            big.to_vec()
        );
        t.delete("maison/a.mp4").await.expect("delete");
        t.delete("maison/a.mp4").await.expect("absent: fine");
        assert!(matches!(
            t.get("maison/a.mp4").await.map(|_| ()),
            Err(TargetError {
                kind: TargetErrorKind::NotFound,
                ..
            })
        ));
        assert!(t.offsite());
    }

    #[tokio::test]
    async fn object_body_error_writes_nothing() {
        let t = ObjectTarget::new(Arc::new(InMemory::new()), String::new(), true);
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        tx.send(Ok(Bytes::from(vec![1u8; 11 * 1024 * 1024])))
            .await
            .expect("send");
        tx.send(Err(std::io::Error::other("disk gone")))
            .await
            .expect("send");
        drop(tx);
        assert!(t.put("x.mp4", rx).await.is_err());
        assert!(t.list("").await.expect("list").is_empty());
    }

    #[test]
    fn s3_describe_hides_the_secret() {
        let t = ObjectTarget::s3(&S3Settings {
            endpoint: Some("https://s3.example.net".to_owned()),
            region: "eu-west-3".to_owned(),
            bucket: "cameras".to_owned(),
            prefix: "nvr".to_owned(),
            access_key_id: "AKIDTEST".to_owned(),
            secret_access_key: rustnvr_core::Secret::new("SECRET-DE-TEST".to_owned()),
        })
        .expect("s3");
        let shown = t.describe();
        assert!(shown.contains("cameras"), "{shown}");
        assert!(!shown.contains("SECRET-DE-TEST"));
        assert!(!format!("{t:?}").contains("SECRET-DE-TEST"));
    }
}
