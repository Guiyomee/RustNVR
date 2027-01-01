//! Backup jobs through the HTTP API: settings, a job to a folder, its
//! files, the recovery sheet, no secret in the answers.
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn backup_job_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    // A finished segment, and one being written.
    let day = dir.path().join("rec/jardin/2026-12-31");
    std::fs::create_dir_all(&day).unwrap();
    std::fs::write(day.join("20261231T101500.000Z.mp4"), b"fake segment").unwrap();
    std::fs::write(day.join("20261231T101600.000Z.mp4.part"), b"being written").unwrap();
    let (nvr, addr) = start(dir.path()).await;

    let (status, caps, _) = json(addr, "GET", "/api/v1/capabilities", "").await;
    assert_eq!((status, caps["backup_jobs"].as_bool()), (200, Some(true)));

    // A job needs the passphrase first.
    let (status, _, text) = json(addr, "POST", "/api/v1/backups/jobs", NAS_JOB).await;
    assert_eq!(status, 400, "{text}");
    let (status, view, text) = json(
        addr,
        "PUT",
        "/api/v1/backups/settings",
        r#"{"origin":"maison","passphrase":"phrase-de-test"}"#,
    )
    .await;
    assert_eq!(status, 200, "{text}");
    assert_eq!(view["has_key"], true);
    assert!(!text.contains("phrase-de-test"));
    let (status, view, text) = json(addr, "POST", "/api/v1/backups/jobs", NAS_JOB).await;
    assert_eq!(status, 200, "{text}");
    assert_eq!(view["jobs"][0]["id"], "nas");
    assert_eq!(view["rule_321"]["copies"], 2);
    // Twice the same id: refused.
    assert_eq!(
        json(addr, "POST", "/api/v1/backups/jobs", NAS_JOB).await.0,
        400
    );

    let root = dir.path().join("nas/.rustnvr-backups/maison");
    // A file being written (`.part`) is not the backup yet.
    let video = wait_for(&root, |p| {
        let p = p.to_string_lossy();
        p.contains("videos/jardin/2026-12-31/20261231T101500.000Z.mp4") && !p.ends_with(".part")
    })
    .await;
    assert!(
        video.to_string_lossy().ends_with(".rnvr"),
        "encrypted: {}",
        video.display()
    );
    wait_for(&root, |p| {
        p.to_string_lossy().contains("/config/") && p.to_string_lossy().ends_with(".rnvrbak")
    })
    .await;
    wait_for(&root, |p| p.to_string_lossy().contains("/db/rustnvr-db-")).await;
    assert!(root.join("rustnvr-backup.json").is_file());
    assert!(
        !files_under(&root)
            .iter()
            .any(|p| p.to_string_lossy().contains(".part"))
    );

    let (status, _, _) = json(addr, "POST", "/api/v1/backups/jobs/nas/test", "").await;
    assert_eq!(status, 200);
    assert_eq!(
        json(addr, "POST", "/api/v1/backups/jobs/nas/run", "")
            .await
            .0,
        200
    );
    assert_eq!(
        json(addr, "POST", "/api/v1/backups/jobs/autre/run", "")
            .await
            .0,
        404
    );

    let (status, _, _) = json(
        addr,
        "POST",
        "/api/v1/backups/recovery",
        r#"{"passphrase":"mauvaise"}"#,
    )
    .await;
    assert_eq!(status, 400);
    let (status, sheet, text) = json(
        addr,
        "POST",
        "/api/v1/backups/recovery",
        r#"{"passphrase":"phrase-de-test"}"#,
    )
    .await;
    assert_eq!(status, 200, "{text}");
    assert_eq!(
        sheet["recovery_code"].as_str().unwrap().split('-').count(),
        14
    );
    assert_eq!(sheet["origin"], "maison");

    // The recovery code opens what was sent.
    let key =
        rustnvr_backup::MasterKey::from_recovery_code(sheet["recovery_code"].as_str().unwrap())
            .unwrap();
    let mut back = Vec::new();
    rustnvr_backup::decode(
        std::fs::read(&video).unwrap().as_slice(),
        &mut back,
        &rustnvr_backup::Encoding {
            compress: false,
            key: Some(key),
        },
    )
    .unwrap();
    assert_eq!(back, b"fake segment");

    // Removing the job leaves its files.
    assert_eq!(
        json(addr, "DELETE", "/api/v1/backups/jobs/nas", "").await.0,
        200
    );
    assert!(video.is_file());
    nvr.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn job_view_has_no_secret() {
    let dir = tempfile::tempdir().unwrap();
    let (nvr, addr) = start(dir.path()).await;
    assert_eq!(
        json(
            addr,
            "PUT",
            "/api/v1/backups/settings",
            r#"{"origin":"maison","passphrase":"phrase-de-test"}"#
        )
        .await
        .0,
        200
    );
    let job = r#"{"id":"cloud","name":"Cloud","enabled":false,
      "target":{"type":"s3","endpoint":"http://127.0.0.1:9","bucket":"b","access_key_id":"AKIDTEST","secret_access_key":"SECRET-DE-TEST"},
      "contents":{"videos":true},"mode":"scheduled","schedule":{"days":[1,2,3,4,5,6,7],"start_hour":1,"end_hour":6},
      "retention":{"kind":"days","days":30},"compression":"off"}"#;
    let (status, view, text) = json(addr, "POST", "/api/v1/backups/jobs", job).await;
    assert_eq!(status, 200, "{text}");
    assert!(!text.contains("SECRET-DE-TEST"), "{text}");
    assert_eq!(view["jobs"][0]["has_secret"], true);
    // Changed without the secret: kept.
    let changed = job
        .replace(r#","secret_access_key":"SECRET-DE-TEST""#, "")
        .replace("Cloud", "Nuage");
    let (status, view, text) = json(addr, "PUT", "/api/v1/backups/jobs/cloud", &changed).await;
    assert_eq!(status, 200, "{text}");
    assert_eq!(view["jobs"][0]["has_secret"], true);
    assert_eq!(view["jobs"][0]["name"], "Nuage");
    let (_, _, text) = json(addr, "GET", "/api/v1/backups", "").await;
    assert!(!text.contains("SECRET-DE-TEST"));
    // The settings file keeps it, owner only.
    let file = dir.path().join("backups.ui.toml");
    assert!(
        std::fs::read_to_string(&file)
            .unwrap()
            .contains("SECRET-DE-TEST")
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    nvr.shutdown().await;
}
