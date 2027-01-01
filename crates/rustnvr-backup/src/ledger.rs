//! What a job has sent: kept by the application (in its database), so that
//! a pass needs not list the destination.

use futures::future::BoxFuture;
use std::collections::HashMap;

/// The record of what one job sent (remote paths, size of the local files).
pub trait Ledger: Send + Sync {
    /// `path` was written (`bytes`: size of the local file).
    fn mark_sent(
        &self,
        path: &str,
        bytes: u64,
        start_ms: Option<i64>,
        sent_ms: i64,
    ) -> BoxFuture<'_, Result<(), String>>;
    /// Size of the local file sent as `path`, if it was.
    fn sent_size(&self, path: &str) -> BoxFuture<'_, Result<Option<u64>, String>>;
    /// Deletions still to make under `prefix`.
    fn pending_count(&self, prefix: &str) -> BoxFuture<'_, Result<u64, String>>;
    /// Deletions to make of the files sent as one of `bases` with any
    /// suffix of an encoding (`""`, `.zst`, `.rnvr`, `.zst.rnvr`).
    fn add_deletes_any_suffix(
        &self,
        bases: &[String],
        since_ms: i64,
    ) -> BoxFuture<'_, Result<(), String>>;
    /// Paths sent under `prefix`, with the size of their local file.
    fn sent_under(&self, prefix: &str) -> BoxFuture<'_, Result<HashMap<String, u64>, String>>;
    /// Paths under `prefix` whose `start_ms` is before `before_ms`, oldest first.
    fn sent_before(
        &self,
        prefix: &str,
        before_ms: i64,
    ) -> BoxFuture<'_, Result<Vec<String>, String>>;
    /// The `limit` oldest paths under `prefix`, with their size.
    fn sent_oldest(
        &self,
        prefix: &str,
        limit: u32,
    ) -> BoxFuture<'_, Result<Vec<(String, u64)>, String>>;
    /// Paths under `prefix` sent since `since_ms`.
    fn sent_since(&self, prefix: &str, since_ms: i64) -> BoxFuture<'_, Result<u64, String>>;
    /// Files and bytes under `prefix`.
    fn totals(&self, prefix: &str) -> BoxFuture<'_, Result<(u64, u64), String>>;
    /// Deletions to make (only paths that were sent are kept).
    fn add_deletes(&self, paths: &[String], since_ms: i64) -> BoxFuture<'_, Result<(), String>>;
    /// Up to `limit` deletions still to make, oldest first.
    fn pending_deletes(&self, limit: u32) -> BoxFuture<'_, Result<Vec<String>, String>>;
    /// `path` was deleted from the target.
    fn deleted(&self, path: &str) -> BoxFuture<'_, Result<(), String>>;
    /// Up to `n` files sent under `prefix`, drawn at random, with their
    /// size (of the local file).
    fn sample(&self, prefix: &str, n: u32) -> BoxFuture<'_, Result<Vec<(String, u64)>, String>>;
}

/// What [`MemoryLedger`] keeps of a file: bytes, start, when sent.
type Entry = (u64, Option<i64>, i64);

/// A [`Ledger`] in memory (tests, tools).
#[derive(Debug, Default)]
pub struct MemoryLedger {
    /// path → (bytes, start_ms, sent_ms)
    files: std::sync::Mutex<std::collections::BTreeMap<String, Entry>>,
    /// path → since_ms
    deletes: std::sync::Mutex<std::collections::BTreeMap<String, i64>>,
}

impl MemoryLedger {
    fn files(&self) -> std::sync::MutexGuard<'_, std::collections::BTreeMap<String, Entry>> {
        self.files.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn deletes(&self) -> std::sync::MutexGuard<'_, std::collections::BTreeMap<String, i64>> {
        self.deletes.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Makes every file look sent `ms` earlier (tests of the guards).
    pub fn age_all(&self, ms: i64) {
        for v in self.files().values_mut() {
            v.2 -= ms;
        }
    }
}

fn ready<T: Send + 'static>(v: T) -> BoxFuture<'static, T> {
    Box::pin(std::future::ready(v))
}

impl Ledger for MemoryLedger {
    fn sample(&self, prefix: &str, n: u32) -> BoxFuture<'_, Result<Vec<(String, u64)>, String>> {
        use ring::rand::SecureRandom as _;
        let mut all: Vec<(String, u64)> = self
            .files()
            .iter()
            .filter(|(p, _)| p.starts_with(prefix))
            .map(|(p, v)| (p.clone(), v.0))
            .collect();
        let rng = ring::rand::SystemRandom::new();
        let mut out = Vec::new();
        while !all.is_empty() && out.len() < n as usize {
            let mut b = [0u8; 4];
            if rng.fill(&mut b).is_err() {
                break;
            }
            let i = u32::from_le_bytes(b) as usize % all.len();
            out.push(all.swap_remove(i));
        }
        ready(Ok(out))
    }

    fn mark_sent(
        &self,
        path: &str,
        bytes: u64,
        start_ms: Option<i64>,
        sent_ms: i64,
    ) -> BoxFuture<'_, Result<(), String>> {
        self.files()
            .insert(path.to_owned(), (bytes, start_ms, sent_ms));
        ready(Ok(()))
    }

    fn sent_size(&self, path: &str) -> BoxFuture<'_, Result<Option<u64>, String>> {
        let size = self.files().get(path).map(|v| v.0);
        ready(Ok(size))
    }

    fn pending_count(&self, prefix: &str) -> BoxFuture<'_, Result<u64, String>> {
        let n = self
            .deletes()
            .keys()
            .filter(|p| p.starts_with(prefix))
            .count();
        ready(Ok(n as u64))
    }

    fn add_deletes_any_suffix(
        &self,
        bases: &[String],
        since_ms: i64,
    ) -> BoxFuture<'_, Result<(), String>> {
        let paths: Vec<String> = bases
            .iter()
            .flat_map(|b| {
                crate::engine::paths::SUFFIXES
                    .iter()
                    .map(move |s| format!("{b}{s}"))
            })
            .collect();
        self.add_deletes(&paths, since_ms)
    }

    fn sent_under(&self, prefix: &str) -> BoxFuture<'_, Result<HashMap<String, u64>, String>> {
        let out = self
            .files()
            .iter()
            .filter(|(p, _)| p.starts_with(prefix))
            .map(|(p, v)| (p.clone(), v.0))
            .collect();
        ready(Ok(out))
    }

    fn sent_before(
        &self,
        prefix: &str,
        before_ms: i64,
    ) -> BoxFuture<'_, Result<Vec<String>, String>> {
        let mut v: Vec<(i64, String)> = self
            .files()
            .iter()
            .filter(|(p, _)| p.starts_with(prefix))
            .filter_map(|(p, v)| v.1.filter(|s| *s < before_ms).map(|s| (s, p.clone())))
            .collect();
        v.sort();
        ready(Ok(v.into_iter().map(|(_, p)| p).collect()))
    }

    fn sent_oldest(
        &self,
        prefix: &str,
        limit: u32,
    ) -> BoxFuture<'_, Result<Vec<(String, u64)>, String>> {
        let mut v: Vec<(bool, i64, i64, String, u64)> = self
            .files()
            .iter()
            .filter(|(p, _)| p.starts_with(prefix))
            .map(|(p, v)| (v.1.is_none(), v.1.unwrap_or(0), v.2, p.clone(), v.0))
            .collect();
        v.sort();
        ready(Ok(v
            .into_iter()
            .take(limit as usize)
            .map(|t| (t.3, t.4))
            .collect()))
    }

    fn sent_since(&self, prefix: &str, since_ms: i64) -> BoxFuture<'_, Result<u64, String>> {
        let n = self
            .files()
            .iter()
            .filter(|(p, v)| p.starts_with(prefix) && v.2 >= since_ms)
            .count();
        ready(Ok(n as u64))
    }

    fn totals(&self, prefix: &str) -> BoxFuture<'_, Result<(u64, u64), String>> {
        let (mut n, mut b) = (0, 0);
        for (_, v) in self.files().iter().filter(|(p, _)| p.starts_with(prefix)) {
            n += 1;
            b += v.0;
        }
        ready(Ok((n, b)))
    }

    fn add_deletes(&self, paths: &[String], since_ms: i64) -> BoxFuture<'_, Result<(), String>> {
        let known: Vec<String> = {
            let files = self.files();
            paths
                .iter()
                .filter(|p| files.contains_key(*p))
                .cloned()
                .collect()
        };
        let mut d = self.deletes();
        for p in known {
            d.entry(p).or_insert(since_ms);
        }
        ready(Ok(()))
    }

    fn pending_deletes(&self, limit: u32) -> BoxFuture<'_, Result<Vec<String>, String>> {
        let mut v: Vec<(i64, String)> = self
            .deletes()
            .iter()
            .map(|(p, s)| (*s, p.clone()))
            .collect();
        v.sort();
        ready(Ok(v
            .into_iter()
            .take(limit as usize)
            .map(|(_, p)| p)
            .collect()))
    }

    fn deleted(&self, path: &str) -> BoxFuture<'_, Result<(), String>> {
        self.files().remove(path);
        self.deletes().remove(path);
        ready(Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn memory_ledger_behaves_like_the_database() {
        let l = MemoryLedger::default();
        l.mark_sent("videos/a/1.mp4", 10, Some(1_000), 5)
            .await
            .expect("mark");
        l.mark_sent("videos/b/1.mp4", 30, Some(500), 6)
            .await
            .expect("mark");
        l.mark_sent("config/x", 3, None, 7).await.expect("mark");
        assert_eq!(l.sent_under("videos/").await.expect("under").len(), 2);
        assert_eq!(
            l.sent_before("videos/", 1_500).await.expect("before"),
            vec!["videos/b/1.mp4".to_owned(), "videos/a/1.mp4".to_owned()]
        );
        assert_eq!(
            l.sent_oldest("", 1).await.expect("oldest"),
            vec![("videos/b/1.mp4".to_owned(), 30)]
        );
        assert_eq!(l.totals("").await.expect("totals"), (3, 43));
        let drawn = l.sample("videos/", 5).await.expect("sample");
        assert_eq!(drawn.len(), 2);
        assert!(drawn.iter().all(|(p, _)| p.starts_with("videos/")));
        assert_eq!(l.sample("", 1).await.expect("sample").len(), 1);
        l.add_deletes(&["videos/a/1.mp4".to_owned(), "nope".to_owned()], 9)
            .await
            .expect("add");
        assert_eq!(
            l.pending_deletes(10).await.expect("pending"),
            vec!["videos/a/1.mp4".to_owned()]
        );
        l.deleted("videos/a/1.mp4").await.expect("deleted");
        assert!(l.pending_deletes(10).await.expect("pending").is_empty());
        assert_eq!(l.totals("").await.expect("totals"), (2, 33));
    }
}
