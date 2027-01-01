//! Restoring through the HTTP API: a folder job saves a segment and the
//! database; the segment deleted here comes back, byte for byte, protected
//! from the retention; the database restored is used at the next start,
//! the previous one kept.
#![allow(clippy::unwrap_used, missing_docs)]

use rustnvr_app::Nvr;
use rustnvr_core::config::Config;
use rustnvr_core::events::event_bus;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

/// Minimal HTTP/1.1 client: status and JSON body.
async fn json(
    addr: SocketAddr,
    method: &str,
    path: &str,
    body: &str,
) -> (u16, serde_json::Value, String) {
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: test\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).await.unwrap();
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&raw[..end]).into_owned();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    let text = String::from_utf8_lossy(&raw[end + 4..]).into_owned();
    (
        status,
        serde_json::from_str(&text).unwrap_or(serde_json::Value::Null),
        text,
    )
}

fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in entries.flatten() {
        if e.path().is_dir() {
            out.extend(files_under(&e.path()));
        } else {
            out.push(e.path());
        }
    }
    out
}

async fn wait_for(dir: &Path, what: impl Fn(&Path) -> bool) -> PathBuf {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Some(p) = files_under(dir).into_iter().find(|p| what(p)) {
                return p;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("file written in time")
}

async fn start(dir: &Path) -> (Nvr, SocketAddr) {
    let config_path = dir.join("config.toml");
    std::fs::create_dir_all(dir.join("nas")).unwrap();
    std::fs::write(
        &config_path,
        format!(
            "[storage]\nrecordings_dir = \"{}\"\n\n[[storage.destinations]]\nid = \"nas\"\nname = \"NAS\"\npath = \"{}\"\nrequire_mount = false\n\n[metrics]\nlog_interval_seconds = 0\n[web]\nlisten = \"127.0.0.1:0\"\nstatic_dir = \"/nonexistent-rustnvr-web\"\n\n[[cameras]]\nid = \"jardin\"\nname = \"Jardin\"\nenabled = false\nmain = {{ url = \"rtsp://127.0.0.1:9/live\" }}\n",
            dir.join("rec").display(),
            dir.join("nas").display(),
        ),
    )
    .unwrap();
    let config = Config::load_with_env(&config_path, |_| None).unwrap();
    let nvr = Nvr::start(&config, event_bus(64)).await.unwrap();
    let addr = nvr.web_addr().unwrap();
    (nvr, addr)
}

const NAS_JOB: &str = r#"{"id":"nas","name":"NAS du salon","enabled":true,
  "target":{"type":"folder","destination":"nas"},
  "contents":{"config":true,"database":true,"videos":true,"images":false},
  "mode":"instant","retention":{"kind":"follow"}}"#;

/// The beginning of an MP4 file.
const SEGMENT: &[u8] = b"\0\0\0\x18ftypisom\0\0\x02\0isomiso2 the rest of a segment";

async fn restore_done(addr: SocketAddr) -> serde_json::Value {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let (status, state, text) = json(addr, "GET", "/api/v1/restore/status", "").await;
            assert_eq!(status, 200, "{text}");
            if state["progress"]["running"] == false {
                return state;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("restored in time")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_backup_is_restored() {
    let dir = tempfile::tempdir().unwrap();
    let day = dir.path().join("rec/jardin/2026-12-31");
    std::fs::create_dir_all(&day).unwrap();
    let segment = day.join("20261231T101500.000Z.mp4");
    std::fs::write(&segment, SEGMENT).unwrap();
    let (nvr, addr) = start(dir.path()).await;
    let (status, caps, _) = json(addr, "GET", "/api/v1/capabilities", "").await;
    assert_eq!((status, caps["restore"].as_bool()), (200, Some(true)));

    let (status, _, text) = json(
        addr,
        "PUT",
        "/api/v1/backups/settings",
        r#"{"origin":"maison","passphrase":"phrase-de-test"}"#,
    )
    .await;
    assert_eq!(status, 200, "{text}");
    let (status, _, text) = json(addr, "POST", "/api/v1/backups/jobs", NAS_JOB).await;
    assert_eq!(status, 200, "{text}");
    let root = dir.path().join("nas/.rustnvr-backups/maison");
    wait_for(&root, |p| {
        let p = p.to_string_lossy();
        p.contains("videos/jardin/2026-12-31/20261231T101500.000Z.mp4") && !p.ends_with(".part")
    })
    .await;
    wait_for(&root, |p| p.to_string_lossy().contains("/db/rustnvr-db-")).await;
    wait_for(&root, |p| p.to_string_lossy().ends_with(".rnvrbak")).await;

    // Lost here.
    std::fs::remove_file(&segment).unwrap();

    // Nothing open yet.
    let (status, _, _) = json(addr, "POST", "/api/v1/restore/run", r#"{"images":true}"#).await;
    assert_eq!(status, 400);
    // A wrong passphrase does not open it.
    let (status, _, _) = json(
        addr,
        "POST",
        "/api/v1/restore/open",
        r#"{"target":{"type":"folder","destination":"nas"},"origin":"maison","passphrase":"mauvaise"}"#,
    )
    .await;
    assert_eq!(status, 400);
    let (status, cat, text) = json(addr, "POST", "/api/v1/restore/open", r#"{"job":"nas"}"#).await;
    assert_eq!(status, 200, "{text}");
    assert!(!text.contains("phrase-de-test"));
    assert_eq!(cat["origin"], "maison");
    assert_eq!(cat["has_passphrase"], true);
    assert_eq!(cat["cameras"][0]["id"], "jardin");
    assert_eq!(cat["cameras"][0]["here"], true);
    assert_eq!(cat["cameras"][0]["days"][0]["day"], "2026-12-31");
    let config = cat["configs"][0]["path"].as_str().unwrap().to_owned();
    let database = cat["databases"][0]["path"].as_str().unwrap().to_owned();

    let (status, preview, text) = json(
        addr,
        "POST",
        "/api/v1/restore/config/inspect",
        &format!(r#"{{"path":"{config}"}}"#),
    )
    .await;
    assert_eq!(status, 200, "{text}");
    assert!(preview["files"].as_array().is_some_and(|f| !f.is_empty()));

    let (status, _, text) = json(
        addr,
        "POST",
        "/api/v1/restore/run",
        &format!(
            r#"{{"database":"{database}","videos":[{{"camera":"jardin","from_day":"2026-12-31","to_day":"2026-12-31"}}],"images":false,"protect":true}}"#
        ),
    )
    .await;
    assert_eq!(status, 202, "{text}");
    let state = restore_done(addr).await;
    let p = &state["progress"];
    assert_eq!(p["errors"].as_array().map(Vec::len), Some(0), "{state}");
    assert_eq!(p["files_done"], 2, "{state}");
    assert_eq!(p["database_ready"], true);
    assert_eq!(std::fs::read(&segment).unwrap(), SEGMENT);
    let (status, ranges, _) = json(addr, "GET", "/api/v1/protected", "").await;
    assert_eq!(status, 200);
    assert!(ranges.to_string().contains("jardin"), "{ranges}");
    assert!(
        files_under(dir.path())
            .iter()
            .any(|f| f.ends_with("rustnvr.db.restore"))
    );

    // Again: the segment is there, not written again.
    let (status, _, _) = json(
        addr,
        "POST",
        "/api/v1/restore/run",
        r#"{"videos":[{"camera":"jardin","from_day":"2026-12-31","to_day":"2026-12-31"}],"protect":false}"#,
    )
    .await;
    assert_eq!(status, 202);
    let state = restore_done(addr).await;
    assert_eq!(state["progress"]["skipped"], 1, "{state}");
    let (status, state, _) = json(addr, "POST", "/api/v1/restore/close", "").await;
    assert_eq!((status, state["open"].as_bool()), (200, Some(false)));
    nvr.shutdown().await;

    // The next start uses the restored database, the previous one kept.
    let (nvr, addr) = start(dir.path()).await;
    let files = files_under(dir.path());
    assert!(!files.iter().any(|f| f.ends_with("rustnvr.db.restore")));
    assert!(
        files
            .iter()
            .any(|f| f.to_string_lossy().contains("rustnvr.db.before-restore-")),
        "{files:?}"
    );
    // The period protected is in the restored database too.
    let (status, ranges, _) = json(addr, "GET", "/api/v1/protected", "").await;
    assert_eq!(status, 200);
    assert!(ranges.to_string().contains("jardin"), "{ranges}");
    nvr.shutdown().await;
}
