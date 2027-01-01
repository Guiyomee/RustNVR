//! Online services of rclone through the HTTP API: the conversation that
//! configures a `local`, an `alias` and an `sftp` service, a test, a backup
//! job writing to one, no secret in the answers nor in the log. Skipped
//! (with a message) when rclone is absent.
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

async fn start(dir: &Path) -> (Nvr, SocketAddr) {
    let config_path = dir.join("config.toml");
    std::fs::write(
        &config_path,
        format!(
            "[storage]\nrecordings_dir = \"{}\"\n\n[metrics]\nlog_interval_seconds = 0\n[web]\nlisten = \"127.0.0.1:0\"\nstatic_dir = \"/nonexistent-rustnvr-web\"\n",
            dir.join("rec").display(),
        ),
    )
    .unwrap();
    let config = Config::load_with_env(&config_path, |_| None).unwrap();
    let nvr = Nvr::start(&config, event_bus(64)).await.unwrap();
    let addr = nvr.web_addr().unwrap();
    (nvr, addr)
}

/// Answers every question of service `name` from `first`, with `answers`
/// or the default.
async fn converse(
    addr: SocketAddr,
    name: &str,
    first: serde_json::Value,
    answers: &[(&str, &str)],
) -> Vec<String> {
    let mut step = first;
    let mut asked = Vec::new();
    while !step["done"].as_bool().unwrap() {
        assert!(asked.len() < 60, "too many questions: {step}");
        let q = &step["question"];
        let qname = q["name"].as_str().unwrap().to_owned();
        let answer = answers.iter().find(|(n, _)| *n == qname).map_or_else(
            || q["default"].as_str().unwrap().to_owned(),
            |(_, a)| (*a).to_owned(),
        );
        asked.push(format!("{qname}:{}", q["kind"].as_str().unwrap()));
        let body = serde_json::json!({ "state": step["state"], "result": answer }).to_string();
        let (status, next, text) = json(
            addr,
            "POST",
            &format!("/api/v1/rclone/remotes/{name}/answer"),
            &body,
        )
        .await;
        assert_eq!(status, 200, "{text}");
        assert!(next["error"].is_null(), "{text}");
        step = next;
    }
    asked
}

fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.path().is_dir() {
            out.extend(files_under(&e.path()));
        } else {
            out.push(e.path());
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rclone_services_through_the_api() {
    rustnvr_app::logging::init(rustnvr_app::logging::LogFormat::Text);
    let dir = tempfile::tempdir().unwrap();
    let (nvr, addr) = start(dir.path()).await;
    let present =
        rustnvr_backup::rclone::works(rustnvr_backup::rclone::program().as_os_str()).await;
    let (status, caps, _) = json(addr, "GET", "/api/v1/capabilities", "").await;
    assert_eq!((status, caps["rclone"].as_bool()), (200, Some(present)));
    let (status, view, text) = json(addr, "GET", "/api/v1/rclone", "").await;
    assert_eq!(status, 200, "{text}");
    if !present {
        eprintln!("rclone absent: test skipped");
        assert_eq!(view["available"], false);
        assert!(view["problem"].is_string());
        nvr.shutdown().await;
        return;
    }
    assert_eq!(
        (
            view["available"].as_bool(),
            view["remotes"].as_array().map(Vec::len)
        ),
        (Some(true), Some(0))
    );
    let (status, providers, _) = json(addr, "GET", "/api/v1/rclone/providers", "").await;
    assert_eq!(status, 200);
    assert!(
        providers
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["name"] == "drive")
    );

    // Names are checked.
    let (status, _, _) = json(
        addr,
        "POST",
        "/api/v1/rclone/remotes",
        r#"{"name":"a b","type":"local"}"#,
    )
    .await;
    assert_eq!(status, 400);

    // `alias` on a folder of the server.
    let root = dir.path().join("envoi");
    std::fs::create_dir_all(&root).unwrap();
    let (status, first, text) = json(
        addr,
        "POST",
        "/api/v1/rclone/remotes",
        r#"{"name":"ici","type":"alias"}"#,
    )
    .await;
    assert_eq!(status, 200, "{text}");
    assert_eq!(first["question"]["name"], "remote");
    let root_text = root.display().to_string();
    converse(addr, "ici", first, &[("remote", &root_text)]).await;
    let (status, _, _) = json(
        addr,
        "POST",
        "/api/v1/rclone/remotes",
        r#"{"name":"ici","type":"local"}"#,
    )
    .await;
    assert_eq!(status, 400, "the name is taken");

    // `sftp`: questions with a password.
    let (status, first, text) = json(
        addr,
        "POST",
        "/api/v1/rclone/remotes",
        r#"{"name":"nas","type":"sftp"}"#,
    )
    .await;
    assert_eq!(status, 200, "{text}");
    let asked = converse(
        addr,
        "nas",
        first,
        &[
            ("host", "nas.example.net"),
            ("user", "bob"),
            ("pass", "MOT-DE-PASSE-SFTP"),
        ],
    )
    .await;
    assert!(asked.contains(&"host:text".to_owned()), "{asked:?}");
    assert!(asked.contains(&"pass:password".to_owned()), "{asked:?}");

    let (status, view, text) = json(addr, "GET", "/api/v1/rclone", "").await;
    assert_eq!(status, 200);
    assert_eq!(
        view["remotes"],
        serde_json::json!([{"name":"ici","type":"alias"},{"name":"nas","type":"sftp"}])
    );
    assert!(
        !text.contains("MOT-DE-PASSE") && !text.contains("bob"),
        "{text}"
    );
    let conf = std::fs::read_to_string(dir.path().join("rclone.ui.conf")).unwrap();
    assert!(!conf.contains("MOT-DE-PASSE-SFTP"));

    let (status, test, text) = json(addr, "POST", "/api/v1/rclone/remotes/ici/test", "").await;
    assert_eq!(status, 200, "{text}");
    assert_eq!(test["type"], "alias");
    assert!(test["free_bytes"].as_u64().is_some());
    assert_eq!(
        json(addr, "POST", "/api/v1/rclone/remotes/absent/test", "")
            .await
            .0,
        404
    );
    // No OAuth asked by these services.
    assert_eq!(
        json(addr, "POST", "/api/v1/rclone/remotes/ici/authorize", "")
            .await
            .0,
        400
    );

    // A backup job writing to the service.
    let (status, _, text) = json(
        addr,
        "PUT",
        "/api/v1/backups/settings",
        r#"{"origin":"maison","passphrase":"phrase-de-test"}"#,
    )
    .await;
    assert_eq!(status, 200, "{text}");
    let job = r#"{"id":"cloud","name":"Nuage","enabled":true,
      "target":{"type":"rclone","remote":"ici","path":"sauvegardes"},
      "contents":{"config":true,"database":false,"videos":false,"images":false},
      "mode":"instant","retention":{"kind":"follow"}}"#;
    let (status, view, text) = json(addr, "POST", "/api/v1/backups/jobs", job).await;
    assert_eq!(status, 200, "{text}");
    assert_eq!(
        view["jobs"][0]["target_label"],
        "service en ligne « ici », dossier « sauvegardes »"
    );
    let (status, answer, text) = json(addr, "POST", "/api/v1/backups/jobs/cloud/test", "").await;
    assert_eq!(status, 200, "{text}");
    assert!(
        answer["target"].as_str().unwrap().contains("alias"),
        "{text}"
    );
    let saved = root.join("sauvegardes/maison");
    tokio::time::timeout(Duration::from_secs(30), async {
        while !files_under(&saved)
            .iter()
            .any(|p| p.to_string_lossy().ends_with(".rnvrbak"))
        {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("configuration sent through rclone");

    // A service in use is kept.
    assert_eq!(
        json(addr, "DELETE", "/api/v1/rclone/remotes/ici", "")
            .await
            .0,
        409
    );
    assert_eq!(
        json(addr, "DELETE", "/api/v1/backups/jobs/cloud", "")
            .await
            .0,
        200
    );
    let (status, view, _) = json(addr, "DELETE", "/api/v1/rclone/remotes/ici", "").await;
    assert_eq!(status, 200);
    assert_eq!(view["remotes"].as_array().map(Vec::len), Some(1));

    let logs = rustnvr_app::logging::buffer().unwrap();
    let (entries, _) = logs.query(0, rustnvr_api::logs::LogLevel::Trace, None, 100_000);
    let all = format!("{entries:?}");
    assert!(all.contains("rclone started"), "the log is read");
    assert!(!all.contains("MOT-DE-PASSE-SFTP"));
    nvr.shutdown().await;
}
