//! Backups received by another RustNVR, end to end: two servers in one
//! test, the receiver creates an origin, the sender a job to it; a segment
//! recorded by the sender becomes a read-only camera of the receiver, with
//! its recordings. A wrong code, or the code of another origin, opens
//! nothing.
#![allow(clippy::unwrap_used, missing_docs)]

use rustnvr_app::Nvr;
use rustnvr_core::config::Config;
use rustnvr_core::events::event_bus;
use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

/// Minimal HTTP/1.1 client: status and body text.
async fn http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    headers: &str,
    body: &str,
) -> (u16, String) {
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: test\r\nConnection: close\r\nContent-Type: application/json\r\n{headers}Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).await.unwrap();
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&raw[..end]).into_owned();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    (
        status,
        String::from_utf8_lossy(&raw[end + 4..]).into_owned(),
    )
}

async fn json(addr: SocketAddr, method: &str, path: &str, body: &str) -> (u16, serde_json::Value) {
    let (status, text) = http(addr, method, path, "", body).await;
    (
        status,
        serde_json::from_str(&text).unwrap_or(serde_json::Value::Null),
    )
}

async fn start(dir: &Path, cameras: &str) -> (Nvr, SocketAddr) {
    let config_path = dir.join("config.toml");
    std::fs::write(
        &config_path,
        format!(
            "[storage]\nrecordings_dir = \"{}\"\n[metrics]\nlog_interval_seconds = 0\n[web]\nlisten = \"127.0.0.1:0\"\nstatic_dir = \"/nonexistent-rustnvr-web\"\n{cameras}",
            dir.join("rec").display(),
        ),
    )
    .unwrap();
    let config = Config::load_with_env(&config_path, |_| None).unwrap();
    let nvr = Nvr::start(&config, event_bus(64)).await.unwrap();
    let addr = nvr.web_addr().unwrap();
    (nvr, addr)
}

/// A small playable segment (one second of a fake H.264 picture).
fn segment() -> Vec<u8> {
    use rustnvr_recorder::fmp4::{self, SampleMeta};
    let params = rustnvr_core::VideoParams {
        codec: rustnvr_core::VideoCodec::H264,
        rfc6381_codec: "avc1.42C01E".into(),
        width: 320,
        height: 240,
        clock_rate: 90_000,
        sample_entry: bytes::Bytes::from_static(&[0, 0, 0, 8, b'a', b'v', b'c', b'1']),
    };
    let mut file = fmp4::init_segment(&params);
    let meta = [SampleMeta {
        duration: 90_000,
        size: 4,
        is_key: true,
    }];
    file.extend_from_slice(&fmp4::fragment_header(1, 0, &meta));
    file.extend_from_slice(&[0, 0, 0, 0]);
    file
}

async fn until<T>(what: &str, mut f: impl AsyncFnMut() -> Option<T>) -> T {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if let Some(v) = f().await {
                return v;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what} in time"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn backups_received_from_another_rustnvr() {
    // The receiver, without cameras of its own.
    let rdir = tempfile::tempdir().unwrap();
    let (receiver, raddr) = start(rdir.path(), "").await;
    let (status, caps) = json(raddr, "GET", "/api/v1/capabilities", "").await;
    assert_eq!((status, caps["vault"].as_bool()), (200, Some(true)));
    let (status, view) = json(raddr, "PUT", "/api/v1/vault", r#"{"enabled":true}"#).await;
    assert_eq!(status, 200, "{view}");
    // `_` is refused in an origin (it separates the camera).
    let (status, _) = json(
        raddr,
        "POST",
        "/api/v1/vault/origins",
        r#"{"id":"la_maison","name":"Maison"}"#,
    )
    .await;
    assert_eq!(status, 400);
    let (status, created) = json(
        raddr,
        "POST",
        "/api/v1/vault/origins",
        r#"{"id":"maison","name":"Maison","show":true}"#,
    )
    .await;
    assert_eq!(status, 200, "{created}");
    let code = created["code"].as_str().unwrap().to_owned();
    assert!(code.starts_with("rnvr1.maison."));
    let (_, other) = json(
        raddr,
        "POST",
        "/api/v1/vault/origins",
        r#"{"id":"autre","name":"Autre"}"#,
    )
    .await;
    let other_code = other["code"].as_str().unwrap().to_owned();
    // The code is given once, never shown again.
    let (_, text) = http(raddr, "GET", "/api/v1/vault", "", "").await;
    assert!(
        !text.contains(&code) && !text.contains(&other_code),
        "{text}"
    );

    // A wrong code, or the code of another origin: refused.
    let bearer = |c: &str| format!("Authorization: Bearer {c}\r\n");
    let list = "/api/v1/vault/maison/list?prefix=";
    assert_eq!(http(raddr, "GET", list, "", "").await.0, 401);
    assert_eq!(
        http(raddr, "GET", list, &bearer("rnvr1.maison.mauvais"), "")
            .await
            .0,
        401
    );
    assert_eq!(
        http(raddr, "GET", list, &bearer(&other_code), "").await.0,
        401
    );
    assert_eq!(http(raddr, "GET", list, &bearer(&code), "").await.0, 200);
    // A code opens nothing else of the API.
    assert_eq!(
        http(
            raddr,
            "GET",
            "/api/v1/vault/maison/file/../../config.toml",
            &bearer(&code),
            ""
        )
        .await
        .0 / 100,
        4
    );

    // The sender: a camera and a finished segment.
    let sdir = tempfile::tempdir().unwrap();
    let day = sdir.path().join("rec/jardin/2026-12-31");
    std::fs::create_dir_all(&day).unwrap();
    std::fs::write(day.join("20261231T101500.000Z.mp4"), segment()).unwrap();
    let (sender, saddr) = start(
        sdir.path(),
        "[[cameras]]\nid = \"jardin\"\nname = \"Jardin\"\nenabled = false\nmain = { url = \"rtsp://127.0.0.1:9/live\" }\n",
    )
    .await;
    assert_eq!(
        json(
            saddr,
            "PUT",
            "/api/v1/backups/settings",
            r#"{"origin":"chez-moi","passphrase":"phrase-de-test"}"#
        )
        .await
        .0,
        200
    );
    let job = format!(
        r#"{{"id":"bureau","name":"Bureau","enabled":true,
          "target":{{"type":"rustnvr","url":"http://{raddr}","token":"{code}"}},
          "contents":{{"config":true,"database":false,"videos":true,"images":false}},
          "mode":"instant","retention":{{"kind":"follow"}}}}"#
    );
    let (status, view) = json(saddr, "POST", "/api/v1/backups/jobs", &job).await;
    assert_eq!(status, 200, "{view}");
    assert_eq!(view["jobs"][0]["has_secret"], true);
    assert!(view["jobs"][0]["offsite"].as_bool().unwrap());
    let (_, text) = http(saddr, "GET", "/api/v1/backups", "", "").await;
    assert!(!text.contains(&code), "the code is never given back");

    let camera = until("received camera", async || {
        let (_, cams) = json(raddr, "GET", "/api/v1/cameras", "").await;
        cams.as_array()?
            .iter()
            .find(|c| c["id"] == "maison__jardin")
            .cloned()
    })
    .await;
    assert_eq!(camera["received_from"], "Maison");
    assert_eq!(camera["name"], "Jardin");
    let from = 1_798_675_200_000_i64; // 2026-12-31T00:00:00Z
    let path = format!(
        "/api/v1/cameras/maison__jardin/recordings?from={from}&to={}",
        from + 86_400_000
    );
    let recordings = until("received recording", async || {
        let (_, r) = json(raddr, "GET", &path, "").await;
        let r = r.as_array()?.clone();
        (!r.is_empty()).then_some(r)
    })
    .await;
    assert_eq!(recordings[0]["start_ms"], 1_798_712_100_000_i64);
    assert_eq!(recordings[0]["duration_ms"], 1_000);
    let url = recordings[0]["url"].as_str().unwrap().to_owned();
    let (status, body) = http(raddr, "GET", &url, "", "").await;
    assert_eq!(status, 200, "{url}");
    assert!(!body.is_empty());

    // Never a storage of the receiver.
    let (_, storage) = http(raddr, "GET", "/api/v1/storage/destinations", "", "").await;
    assert!(!storage.contains("vault-maison"), "{storage}");
    // The sender lists what it sent, under its own names.
    let (status, listed) = http(raddr, "GET", list, &bearer(&code), "").await;
    assert_eq!(status, 200);
    assert!(
        listed.contains("videos/jardin/2026-12-31/20261231T101500.000Z.mp4"),
        "{listed}"
    );
    // The configuration is there, sealed by the passphrase.
    assert!(listed.contains("config/rustnvr-config-"), "{listed}");

    sender.shutdown().await;
    receiver.shutdown().await;
}
