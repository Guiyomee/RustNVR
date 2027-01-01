//! Webhook addresses encrypted in `webhooks.ui.toml` with the key of the
//! environment: written, read back, sealed when left in clear, backed up.
#![allow(clippy::unwrap_used, missing_docs)]

use rustnvr_app::{Nvr, backup};
use rustnvr_core::config::{Config, MANAGED_CAMERAS_FILE, MANAGED_WEBHOOKS_FILE};
use rustnvr_core::events::event_bus;
use rustnvr_core::sealed;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::Path;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

const URL: &str = "https://discord.com/api/webhooks/1/s3cret-address";
const CAMERA_URL: &str = "rtsp://127.0.0.1:9/live";

/// Status and body of a JSON request.
async fn http(addr: SocketAddr, method: &str, path: &str, body: &str) -> (u16, String) {
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: test\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).await.unwrap();
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    (status, body.to_owned())
}

/// The key is read once per program: the test below runs in its own process,
/// with the key in its environment.
#[test]
fn webhook_addresses_are_encrypted_with_the_key() {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "with_the_key", "--ignored", "--nocapture"])
        .env(sealed::KEY_ENV, "une clé assez longue pour l'essai")
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{text}");
    assert!(text.contains("1 passed"), "{text}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "run by webhook_addresses_are_encrypted_with_the_key, with a key"]
async fn with_the_key() {
    if std::env::var_os(sealed::KEY_ENV).is_none() {
        return;
    }
    sealed::init_from_env().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.toml");
    let hooks_path = dir.path().join(MANAGED_WEBHOOKS_FILE);
    let cameras_path = dir.path().join(MANAGED_CAMERAS_FILE);
    let read = |p: &Path| std::fs::read_to_string(p).unwrap();
    let load = || Config::load_with_env(&config_path, |_| None).unwrap();
    std::fs::write(
        &config_path,
        format!(
            "[storage]\nrecordings_dir = \"{}\"\n[metrics]\nlog_interval_seconds = 0\n[web]\nlisten = \"127.0.0.1:0\"\nstatic_dir = \"/nonexistent-rustnvr-web\"\n",
            dir.path().join("rec").display()
        ),
    )
    .unwrap();

    // Files written before addresses were encrypted: read, then sealed.
    std::fs::write(
        &hooks_path,
        format!("[[webhooks]]\nname = \"salon\"\nurl = \"{URL}\"\n"),
    )
    .unwrap();
    std::fs::write(
        &cameras_path,
        format!(
            "[[cameras]]\nid = \"rue\"\nenabled = false\nmain = {{ url = \"{CAMERA_URL}\", username = \"nvr\", password = \"s3cret-cam\" }}\n"
        ),
    )
    .unwrap();
    assert_eq!(load().webhooks[0].url, URL);
    assert_eq!(
        backup::seal_files(&config_path),
        [MANAGED_CAMERAS_FILE, MANAGED_WEBHOOKS_FILE]
    );
    let stored = read(&hooks_path);
    assert!(stored.contains(sealed::PREFIX), "{stored}");
    assert!(!stored.contains("discord.com"), "{stored}");
    // The addresses of the cameras stay readable, not their passwords.
    let cameras = read(&cameras_path);
    assert!(cameras.contains(CAMERA_URL), "{cameras}");
    assert!(!cameras.contains("s3cret-cam"), "{cameras}");
    assert!(
        backup::seal_files(&config_path).is_empty(),
        "already sealed"
    );
    let config = load();
    assert_eq!(config.webhooks[0].url, URL);

    // Written by the interface: sealed at once, given in clear by the API.
    let nvr = Nvr::start(&config, event_bus(64)).await.unwrap();
    let addr = nvr.web_addr().unwrap();
    let topic = "https://ntfy.sh/s3cret-topic";
    let body = format!(
        r#"[{{"name":"salon","url":"{URL}"}},{{"name":"mobile","url":"{topic}","kind":"ntfy"}}]"#
    );
    let (status, answer) = http(addr, "PUT", "/api/v1/webhooks", &body).await;
    assert_eq!(status, 200, "{answer}");
    assert!(answer.contains(topic), "{answer}");
    nvr.shutdown().await;
    let stored = read(&hooks_path);
    assert_eq!(stored.matches(sealed::PREFIX).count(), 2, "{stored}");
    assert!(!stored.contains("s3cret"), "{stored}");
    let urls = |c: Config| c.webhooks.into_iter().map(|w| w.url).collect::<Vec<_>>();
    assert_eq!(urls(load()), [URL, topic]);

    // A backup carries the addresses in clear inside its own encryption, so
    // that it restores with another key or none.
    let saved = backup::collect(&config_path, BTreeMap::new(), 1).unwrap();
    let text = &saved.files[MANAGED_WEBHOOKS_FILE];
    assert!(text.contains(URL) && text.contains(topic), "{text}");
    assert!(!text.contains(sealed::PREFIX), "{text}");
    let file = backup::seal(&saved, "phrase-de-test").unwrap();
    let opened = backup::open(&file, "phrase-de-test").unwrap();
    let models = dir.path().join("models");
    let state = |p: backup::Preview| {
        p.files
            .into_iter()
            .find(|f| f.0 == MANAGED_WEBHOOKS_FILE)
            .map(|f| f.1)
    };
    // Compared in clear: sealing again does not make it « changed ».
    let same = backup::preview(&config_path, &opened, &models);
    assert!(same.problems.is_empty(), "{:?}", same.problems);
    assert_eq!(state(same), Some(backup::FileState::Same));
    std::fs::remove_file(&hooks_path).unwrap();
    let chosen = [MANAGED_WEBHOOKS_FILE.to_owned()];
    assert_eq!(
        backup::restore(&config_path, &opened, &chosen, &models).unwrap(),
        chosen
    );
    assert_eq!(urls(load()), [URL, topic]);
    // Sealed at the next start, like the other secrets.
    assert_eq!(backup::seal_files(&config_path), chosen);
    assert!(!read(&hooks_path).contains("s3cret"));
    assert_eq!(urls(load()), [URL, topic]);
}
