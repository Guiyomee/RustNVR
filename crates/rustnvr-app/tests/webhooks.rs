//! Notifications from an event to a messaging service: a webhook that gets
//! every message, another only the videos (`clip_only`), in the language of
//! RustNVR.
#![allow(clippy::unwrap_used, missing_docs)]

use rustnvr_app::Nvr;
use rustnvr_core::NvrEvent;
use rustnvr_core::config::Config;
use rustnvr_core::events::event_bus;
use rustnvr_testkit::{Fixture, MockRtspServer, MockServerConfig};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

/// The status of a JSON request.
async fn http(addr: SocketAddr, method: &str, path: &str, body: &str) -> u16 {
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: test\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).await.unwrap();
    let text = String::from_utf8_lossy(&raw);
    text.split(' ').nth(1).unwrap().parse().unwrap()
}

/// A fake ntfy server: the first line of each request and the first bytes
/// of its body.
async fn fake_ntfy() -> (SocketAddr, Arc<Mutex<Vec<(String, Vec<u8>)>>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let received = Arc::new(Mutex::new(Vec::new()));
    let list = received.clone();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = listener.accept().await.unwrap();
            let list = list.clone();
            tokio::spawn(async move {
                let mut raw = Vec::new();
                let mut buf = vec![0u8; 65536];
                let (head, length) = loop {
                    let n = s.read(&mut buf).await.unwrap();
                    if n == 0 {
                        return;
                    }
                    raw.extend_from_slice(&buf[..n]);
                    if let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&raw[..end]).into_owned();
                        let length = head
                            .to_ascii_lowercase()
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length: ")?.parse().ok())
                            .unwrap_or(0);
                        raw.drain(..end + 4);
                        break (head, length);
                    }
                };
                while raw.len() < length {
                    let n = s.read(&mut buf).await.unwrap();
                    if n == 0 {
                        return;
                    }
                    raw.extend_from_slice(&buf[..n]);
                }
                raw.truncate(32);
                let line = head.lines().next().unwrap_or_default().to_owned();
                list.lock().unwrap().push((line, raw));
                s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await
                    .unwrap();
            });
        }
    });
    (addr, received)
}

fn ffmpeg_installed() -> bool {
    std::process::Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_ok_and(|o| o.status.success())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_video_alone_or_after_the_messages() {
    let dir = tempfile::tempdir().unwrap();
    // At its real speed: the recordings follow the clock, as the events.
    let mut camera = MockServerConfig::new(Fixture::h264());
    let ticks = u64::from(camera.fixture.ticks_per_frame());
    camera.frame_interval = Duration::from_micros(ticks * 1_000_000 / 90_000);
    let camera = MockRtspServer::start(camera).await.unwrap();
    let url = camera.url();
    let config_path = dir.path().join("config.toml");
    std::fs::write(
        &config_path,
        format!(
            r#"
            [storage]
            recordings_dir = "{rec}"
            [recording]
            segment_seconds = 5
            [metrics]
            log_interval_seconds = 0
            [web]
            listen = "127.0.0.1:0"
            static_dir = "/nonexistent-rustnvr-web"
            [[cameras]]
            id = "garden"
            name = "Garden"
            main = {{ url = "{url}" }}
            [[cameras]]
            id = "hall"
            name = "Hall"
            main = {{ url = "{url}" }}
            record = {{ enabled = false }}
            "#,
            rec = dir.path().join("rec").display()
        ),
    )
    .unwrap();
    let config = Config::load_with_env(&config_path, |_| None).unwrap();
    let events = event_bus(1024);
    let mut rx = events.subscribe();
    let nvr = Nvr::start(&config, events).await.unwrap();
    let addr = nvr.web_addr().unwrap();

    let (ntfy, received) = fake_ntfy().await;
    let hooks = format!(
        r#"[{{"name":"all","url":"http://{ntfy}/all","kind":"ntfy","events":["motion","end"],"clip":true}},
            {{"name":"video","url":"http://{ntfy}/video","kind":"ntfy","events":["motion","end"],"clip":true,"clip_only":true,
              "messages":{{"clip":{{"title":"Seen: {{objet}}"}}}}}}]"#
    );
    assert_eq!(http(addr, "PUT", "/api/v1/webhooks", &hooks).await, 200);
    let language = r#"{"language":"en"}"#;
    let status = http(addr, "PUT", "/api/v1/settings/language", language).await;
    assert!(status < 300, "{status}");

    // Recording for good before the event.
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if let Ok(NvrEvent::SegmentFinished(_)) = rx.recv().await {
                break;
            }
        }
    })
    .await
    .expect("the garden records");
    for id in ["garden", "hall"] {
        let path = format!("/api/v1/cameras/{id}/events");
        let status = http(addr, "POST", &path, r#"{"seconds":1}"#).await;
        assert!(status < 300, "{id}: {status}");
    }

    // The videos come once the segments are finished.
    let lines = |topic: &str| -> Vec<(String, Vec<u8>)> {
        let start = format!("POST /{topic}?");
        let all = received.lock().unwrap();
        all.iter()
            .filter(|(l, _)| l.starts_with(&start))
            .cloned()
            .collect()
    };
    let videos = if ffmpeg_installed() { 1 } else { 0 };
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    while (lines("video").len() < 2 || lines("all").len() < 2 + videos)
        && tokio::time::Instant::now() < deadline
    {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    // Whatever else would still come.
    tokio::time::sleep(Duration::from_secs(2)).await;
    let (all, alone) = (lines("all"), lines("video"));
    let count = |list: &[(String, Vec<u8>)], what: &str| {
        list.iter().filter(|(l, _)| l.contains(what)).count()
    };
    assert_eq!(count(&all, "title=End+of+the+event+"), 2, "{all:?}");
    assert_eq!(count(&all, "evenement.mp4"), videos, "{all:?}");

    // One message per event: the video, or the alert without one.
    assert_eq!(alone.len(), 2, "{alone:?}");
    assert_eq!(count(&alone, "title=End+of+the+event+"), 0, "{alone:?}");
    assert_eq!(
        count(&alone, "title=Manual+event+%C2%B7+Hall"),
        1,
        "no recording, no video: the alert, {alone:?}"
    );
    if videos == 1 {
        let (line, body) = alone
            .iter()
            .find(|(l, _)| l.contains("evenement.mp4"))
            .expect("the video of the garden");
        assert!(line.contains("title=Seen%3A+Manual+event"), "{line}");
        assert!(line.contains("Video+of+"), "{line}");
        assert_eq!(&body[4..8], b"ftyp", "an MP4 file");
    }
    nvr.shutdown().await;
}
