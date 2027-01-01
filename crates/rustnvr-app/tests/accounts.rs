//! Accounts and sessions through the HTTP API: first administrator, cookie
//! session, viewer role, failed-login lockout, logout, cross-origin refusal.
#![allow(clippy::unwrap_used, missing_docs)]

use rustnvr_app::Nvr;
use rustnvr_core::config::Config;
use rustnvr_core::events::event_bus;
use rustnvr_testkit::{Fixture, MockRtspServer, MockServerConfig};
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

struct Reply {
    status: u16,
    headers: String,
    body: serde_json::Value,
}

/// Minimal HTTP/1.1 client with extra request headers.
async fn http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    body: Option<&str>,
    extra: &str,
) -> Reply {
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    let body = body.unwrap_or("");
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: test\r\nConnection: close\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).await.unwrap();
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, rest) = text.split_once("\r\n\r\n").unwrap();
    Reply {
        status: head.split(' ').nth(1).unwrap().parse().unwrap(),
        headers: head.to_owned(),
        body: serde_json::from_str(rest).unwrap_or(serde_json::Value::Null),
    }
}

fn session_cookie(r: &Reply) -> String {
    let line = r
        .headers
        .lines()
        .find(|l| {
            l.to_ascii_lowercase()
                .starts_with("set-cookie: rustnvr_session=")
        })
        .unwrap();
    assert!(
        line.contains("HttpOnly") && line.contains("SameSite=Strict"),
        "{line}"
    );
    let value = line.split_once(": ").unwrap().1.split(';').next().unwrap();
    format!("Cookie: {value}\r\n")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn accounts_sessions_and_roles() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.toml");
    std::fs::write(
        &config_path,
        format!(
            "[storage]\nrecordings_dir = \"{}\"\n[metrics]\nlog_interval_seconds = 0\n[web]\nlisten = \"127.0.0.1:0\"\nstatic_dir = \"/nonexistent-rustnvr-web\"\n",
            dir.path().join("rec").display()
        ),
    )
    .unwrap();
    let config = Config::load_with_env(&config_path, |_| None).unwrap();
    let nvr = Nvr::start(&config, event_bus(64)).await.unwrap();
    let addr = nvr.web_addr().unwrap();

    // No account yet: open access, the first administrator can be created.
    let r = http(addr, "GET", "/api/v1/auth/status", None, "").await;
    assert_eq!(
        (r.body["required"].as_bool(), r.body["setup"].as_bool()),
        (Some(false), Some(true))
    );
    let r = http(
        addr,
        "POST",
        "/api/v1/auth/setup",
        Some(r#"{"username":"admin","password":"court"}"#),
        "",
    )
    .await;
    assert_eq!(r.status, 400, "password too short");
    let r = http(
        addr,
        "POST",
        "/api/v1/auth/setup",
        Some(r#"{"username":"admin","password":"tres-secret-1"}"#),
        "",
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let admin = session_cookie(&r);

    // Now every API route needs a session (no browser Basic prompt).
    let r = http(addr, "GET", "/api/v1/cameras", None, "").await;
    assert_eq!(r.status, 401);
    // Except the container health check, which says nothing more.
    let r = http(addr, "GET", "/api/v1/health", None, "").await;
    assert_eq!((r.status, r.body["status"].as_str()), (200, Some("ok")));
    assert!(!r.headers.to_ascii_lowercase().contains("www-authenticate"));
    // And the translation files next to the configuration (the login page is
    // translated too).
    std::fs::create_dir_all(dir.path().join("lang")).unwrap();
    std::fs::write(
        dir.path().join("lang/da.json"),
        r#"{"common.cancel":"Annuller","common.close":"","language.name":"Dansk"}"#,
    )
    .unwrap();
    std::fs::write(dir.path().join("lang/notes.json"), r#"{"a.b":"x"}"#).unwrap();
    let r = http(addr, "GET", "/api/v1/languages", None, "").await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.body["languages"],
        serde_json::json!([{ "code": "da", "name": "Dansk", "translated": 2 }])
    );
    let r = http(addr, "GET", "/api/v1/languages/da", None, "").await;
    assert_eq!(
        (r.status, r.body["common.cancel"].as_str()),
        (200, Some("Annuller"))
    );
    for missing in [
        "/api/v1/languages/notes",
        "/api/v1/languages/de",
        "/api/v1/languages/da.json",
    ] {
        assert_eq!(
            http(addr, "GET", missing, None, "").await.status,
            404,
            "{missing}"
        );
    }
    assert_eq!(
        http(addr, "GET", "/api/v1/cameras", None, &admin)
            .await
            .status,
        200
    );
    let r = http(
        addr,
        "POST",
        "/api/v1/auth/setup",
        Some(r#"{"username":"x","password":"tres-secret-2"}"#),
        "",
    )
    .await;
    assert_eq!(r.status, 409, "setup only once");

    // A viewer can watch but not change anything.
    let r = http(
        addr,
        "POST",
        "/api/v1/users",
        Some(r#"{"username":"lecteur","password":"lecteur-123","role":"viewer"}"#),
        &admin,
    )
    .await;
    assert_eq!(r.status, 201, "{}", r.body);
    let r = http(
        addr,
        "POST",
        "/api/v1/auth/login",
        Some(r#"{"username":"lecteur","password":"lecteur-123"}"#),
        "",
    )
    .await;
    assert_eq!((r.status, r.body["role"].as_str()), (200, Some("viewer")));
    let viewer = session_cookie(&r);
    // The settings have no page for a viewer: not readable either.
    for path in ["settings", "mqtt", "storage/destinations", "audit"] {
        assert_eq!(
            http(addr, "GET", &format!("/api/v1/{path}"), None, &viewer)
                .await
                .status,
            403,
            "{path}"
        );
    }
    assert_eq!(
        http(addr, "GET", "/api/v1/storage", None, &viewer)
            .await
            .status,
        200
    );
    let r = http(addr, "PUT", "/api/v1/mqtt", Some("{}"), &viewer).await;
    assert_eq!(r.status, 403);
    assert_eq!(
        http(addr, "GET", "/api/v1/users", None, &viewer)
            .await
            .status,
        403,
        "the list of accounts is for administrators"
    );
    let r = http(addr, "DELETE", "/api/v1/users/admin", None, &admin).await;
    assert_eq!(r.status, 409, "last administrator kept");

    // Cross-origin changes are refused even with a valid session.
    let evil = format!("{admin}Origin: https://evil.example\r\n");
    assert_eq!(
        http(addr, "DELETE", "/api/v1/users/lecteur", None, &evil)
            .await
            .status,
        403
    );

    // Five failures lock the account for a while.
    for _ in 0..5 {
        let r = http(
            addr,
            "POST",
            "/api/v1/auth/login",
            Some(r#"{"username":"lecteur","password":"faux-faux"}"#),
            "",
        )
        .await;
        assert_eq!(r.status, 401);
    }
    let r = http(
        addr,
        "POST",
        "/api/v1/auth/login",
        Some(r#"{"username":"lecteur","password":"lecteur-123"}"#),
        "",
    )
    .await;
    assert_eq!(r.status, 429, "{}", r.body);

    // Logout ends the session.
    assert_eq!(
        http(addr, "POST", "/api/v1/auth/logout", None, &viewer)
            .await
            .status,
        204
    );
    assert_eq!(
        http(addr, "GET", "/api/v1/cameras", None, &viewer)
            .await
            .status,
        401
    );
    // Changing a password ends the account's sessions.
    let r = http(
        addr,
        "PUT",
        "/api/v1/users/lecteur",
        Some(r#"{"password":"nouveau-pass-1"}"#),
        &admin,
    )
    .await;
    assert_eq!(r.status, 204);
    nvr.shutdown().await;
}

/// Basic credentials, accepted on every route, are locked out like the login
/// page; a WebSocket opened by a page of another origin is refused even with
/// a valid session.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn basic_guessing_is_locked_and_websockets_check_their_origin() {
    use base64::Engine as _;
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.toml");
    std::fs::write(
        &config_path,
        format!(
            "[storage]\nrecordings_dir = \"{}\"\n[metrics]\nlog_interval_seconds = 0\n[web]\nlisten = \"127.0.0.1:0\"\nstatic_dir = \"/nonexistent-rustnvr-web\"\n",
            dir.path().join("rec").display()
        ),
    )
    .unwrap();
    let config = Config::load_with_env(&config_path, |_| None).unwrap();
    let nvr = Nvr::start(&config, event_bus(64)).await.unwrap();
    let addr = nvr.web_addr().unwrap();
    let r = http(
        addr,
        "POST",
        "/api/v1/auth/setup",
        Some(r#"{"username":"admin","password":"tres-secret-1"}"#),
        "",
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let admin = session_cookie(&r);
    let basic = |password: &str| {
        let b64 = base64::engine::general_purpose::STANDARD.encode(format!("admin:{password}"));
        format!("Authorization: Basic {b64}\r\n")
    };

    // The right password works with Basic.
    let r = http(
        addr,
        "GET",
        "/api/v1/cameras",
        None,
        &basic("tres-secret-1"),
    )
    .await;
    assert_eq!(r.status, 200);
    // Five wrong ones lock it, the right one included, for a while.
    for _ in 0..5 {
        let r = http(addr, "GET", "/api/v1/cameras", None, &basic("devine")).await;
        assert_eq!(r.status, 401);
    }
    let r = http(
        addr,
        "GET",
        "/api/v1/cameras",
        None,
        &basic("tres-secret-1"),
    )
    .await;
    assert_eq!(r.status, 429, "{}", r.body);
    // The page's login is locked too (same account, same address).
    let r = http(
        addr,
        "POST",
        "/api/v1/auth/login",
        Some(r#"{"username":"admin","password":"tres-secret-1"}"#),
        "",
    )
    .await;
    assert_eq!(r.status, 429);
    // An open session still works.
    assert_eq!(
        http(addr, "GET", "/api/v1/cameras", None, &admin)
            .await
            .status,
        200
    );

    // WebSocket from another origin: refused before the upgrade.
    let upgrade = "Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n";
    let evil = format!("{admin}{upgrade}Origin: https://other.example:8443\r\n");
    let r = http(addr, "GET", "/api/v1/ws", None, &evil).await;
    assert_eq!(r.status, 403, "{}", r.body);
    // Same origin: switched to WebSocket (the status line is enough).
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    let req = format!(
        "GET /api/v1/ws HTTP/1.1\r\nHost: test\r\n{admin}{upgrade}Origin: http://test\r\n\r\n"
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut first = [0u8; 12];
    tokio::time::timeout(std::time::Duration::from_secs(5), s.read_exact(&mut first))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&first, b"HTTP/1.1 101");
}

/// A server with an administrator (`admin`, `tres-secret-1`) and a viewer
/// (`lecteur`, `lecteur-123`): the server, its address and both sessions.
async fn admin_and_viewer(dir: &std::path::Path) -> (Nvr, SocketAddr, String, String) {
    let config_path = dir.join("config.toml");
    std::fs::write(
        &config_path,
        format!(
            "[storage]\nrecordings_dir = \"{}\"\n[metrics]\nlog_interval_seconds = 0\n[web]\nlisten = \"127.0.0.1:0\"\nstatic_dir = \"/nonexistent-rustnvr-web\"\n",
            dir.join("rec").display()
        ),
    )
    .unwrap();
    let config = Config::load_with_env(&config_path, |_| None).unwrap();
    let nvr = Nvr::start(&config, event_bus(64)).await.unwrap();
    let addr = nvr.web_addr().unwrap();
    let r = http(
        addr,
        "POST",
        "/api/v1/auth/setup",
        Some(r#"{"username":"admin","password":"tres-secret-1"}"#),
        "",
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let admin = session_cookie(&r);
    let r = http(
        addr,
        "POST",
        "/api/v1/users",
        Some(r#"{"username":"lecteur","password":"lecteur-123","role":"viewer"}"#),
        &admin,
    )
    .await;
    assert_eq!(r.status, 201, "{}", r.body);
    let r = http(
        addr,
        "POST",
        "/api/v1/auth/login",
        Some(r#"{"username":"lecteur","password":"lecteur-123"}"#),
        "",
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let viewer = session_cookie(&r);
    (nvr, addr, admin, viewer)
}

/// The settings of a camera (stream address with its path and parameters,
/// user name) go to administrators only: never to a viewer or a read-only
/// token, by the REST API or the state WebSocket.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stream_addresses_for_administrators_only() {
    let dir = tempfile::tempdir().unwrap();
    let (nvr, addr, admin, viewer) = admin_and_viewer(dir.path()).await;
    let new = r#"{"id":"cour","name":"Cour","main":{"url":"rtsp://127.0.0.1:9/Streaming/Channels/101?token=t0ps3cret","username":"gardien","password":"s3cret"}}"#;
    let r = http(addr, "POST", "/api/v1/cameras", Some(new), &admin).await;
    assert_eq!(r.status, 201, "{}", r.body);
    let r = http(addr, "GET", "/api/v1/cameras/cour", None, &admin).await;
    assert_eq!(
        (
            r.body["edit"]["main_url"].as_str(),
            r.body["edit"]["username"].as_str()
        ),
        (
            Some("rtsp://127.0.0.1:9/Streaming/Channels/101?token=t0ps3cret"),
            Some("gardien")
        ),
        "{}",
        r.body
    );
    let r = http(
        addr,
        "POST",
        "/api/v1/auth/tokens",
        Some(r#"{"name":"Tablette","read_only":true}"#),
        &admin,
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let reading = format!(
        "Authorization: Bearer {}\r\n",
        r.body["token"].as_str().unwrap()
    );
    let hidden = |text: &str| {
        !text.contains("t0ps3cret") && !text.contains("Streaming") && !text.contains("gardien")
    };
    for (who, extra) in [("viewer", &viewer), ("read-only token", &reading)] {
        for path in ["/api/v1/cameras", "/api/v1/cameras/cour"] {
            let r = http(addr, "GET", path, None, extra).await;
            assert_eq!(r.status, 200, "{who} {path}: {}", r.body);
            assert!(
                r.body.to_string().contains("Cour"),
                "{who} {path}: {}",
                r.body
            );
            assert!(hidden(&r.body.to_string()), "{who} {path}: {}", r.body);
        }
    }
    let mut ws = ws_open(addr, "/api/v1/ws", &viewer).await.unwrap();
    let messages = serde_json::Value::Array(ws_messages(&mut ws, Duration::from_secs(2)).await);
    assert!(
        messages
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["type"] == "camera" && m["camera"]["id"] == "cour"),
        "{messages}"
    );
    assert!(hidden(&messages.to_string()), "{messages}");
    nvr.shutdown().await;
}

/// A valid session sent with someone else's Basic credentials neither checks
/// nor resets their failure count: an account cannot guess the
/// administrator's password by resetting the lockout between tries.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_does_not_reset_the_guessing_count() {
    let dir = tempfile::tempdir().unwrap();
    let (nvr, addr, admin, viewer) = admin_and_viewer(dir.path()).await;
    let guess = basic("admin", "devine");
    for _ in 0..4 {
        let r = http(addr, "GET", "/api/v1/cameras", None, &guess).await;
        assert_eq!(r.status, 401);
    }
    // The viewer's own session answers; the guess beside it is not looked at.
    let both = format!("{viewer}{guess}");
    let r = http(addr, "GET", "/api/v1/cameras", None, &both).await;
    assert_eq!(r.status, 200, "{}", r.body);
    // So the fifth failure locks the account, the right password included.
    let r = http(addr, "GET", "/api/v1/cameras", None, &guess).await;
    assert_eq!(r.status, 401);
    let right = basic("admin", "tres-secret-1");
    let r = http(addr, "GET", "/api/v1/cameras", None, &right).await;
    assert_eq!(r.status, 429, "{}", r.body);
    // Open sessions still work, even with stale Basic credentials beside.
    for extra in [&admin, &both] {
        let r = http(addr, "GET", "/api/v1/cameras", None, extra).await;
        assert_eq!(r.status, 200, "{}", r.body);
    }
    nvr.shutdown().await;
}

/// The public `/auth/status` reads Basic credentials too: its failures count
/// like everywhere else, so it cannot be used to guess a password.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn auth_status_counts_basic_failures() {
    let dir = tempfile::tempdir().unwrap();
    let (nvr, addr, admin, _) = admin_and_viewer(dir.path()).await;
    let status = "/api/v1/auth/status";
    let right = basic("admin", "tres-secret-1");
    let r = http(addr, "GET", status, None, &right).await;
    assert_eq!(r.body["user"]["username"], "admin", "{}", r.body);
    for _ in 0..5 {
        let r = http(addr, "GET", status, None, &basic("admin", "devine")).await;
        assert_eq!(
            (r.status, r.body["user"].is_null()),
            (200, true),
            "{}",
            r.body
        );
    }
    // Locked: the right password is no longer checked, here or elsewhere.
    let r = http(addr, "GET", status, None, &right).await;
    assert!(r.body["user"].is_null(), "{}", r.body);
    let r = http(addr, "GET", "/api/v1/cameras", None, &right).await;
    assert_eq!(r.status, 429, "{}", r.body);
    // The page's session still says who is logged in.
    let r = http(addr, "GET", status, None, &admin).await;
    assert_eq!(r.body["user"]["username"], "admin", "{}", r.body);
    nvr.shutdown().await;
}

/// A viewer limited to one camera does not hear of the others; logins and
/// changes are written to the activity log, read by administrators.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn viewers_limited_to_cameras_and_activity_log() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.toml");
    std::fs::write(
        &config_path,
        format!(
            r#"
            [storage]
            recordings_dir = "{rec}"
            [metrics]
            log_interval_seconds = 0
            [web]
            listen = "127.0.0.1:0"
            static_dir = "/nonexistent-rustnvr-web"
            [[cameras]]
            id = "jardin"
            main = {{ url = "rtsp://127.0.0.1:1/a" }}
            [[cameras]]
            id = "garage"
            main = {{ url = "rtsp://127.0.0.1:1/b" }}
            "#,
            rec = dir.path().join("rec").display()
        ),
    )
    .unwrap();
    let config = Config::load_with_env(&config_path, |_| None).unwrap();
    let nvr = Nvr::start(&config, event_bus(64)).await.unwrap();
    let addr = nvr.web_addr().unwrap();
    let r = http(
        addr,
        "POST",
        "/api/v1/auth/setup",
        Some(r#"{"username":"admin","password":"tres-secret-1"}"#),
        "",
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let admin = session_cookie(&r);

    let r = http(
        addr,
        "POST",
        "/api/v1/users",
        Some(
            r#"{"username":"voisin","password":"voisin-1234","role":"viewer","cameras":["nulle-part"]}"#,
        ),
        &admin,
    )
    .await;
    assert_eq!(r.status, 400, "unknown camera: {}", r.body);
    let r = http(
        addr,
        "POST",
        "/api/v1/users",
        Some(
            r#"{"username":"voisin","password":"voisin-1234","role":"viewer","cameras":["jardin"]}"#,
        ),
        &admin,
    )
    .await;
    assert_eq!(r.status, 201, "{}", r.body);
    let r = http(addr, "GET", "/api/v1/users", None, &admin).await;
    let account = r
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == "voisin")
        .unwrap();
    assert_eq!(account["cameras"], serde_json::json!(["jardin"]));

    let r = http(
        addr,
        "POST",
        "/api/v1/auth/login",
        Some(r#"{"username":"voisin","password":"voisin-1234"}"#),
        "",
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["cameras"], serde_json::json!(["jardin"]));
    let voisin = session_cookie(&r);
    let ids = |r: &Reply| {
        r.body
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let r = http(addr, "GET", "/api/v1/cameras", None, &voisin).await;
    assert_eq!(ids(&r), ["jardin"]);
    let r = http(addr, "GET", "/api/v1/cameras", None, &admin).await;
    assert_eq!(ids(&r).len(), 2);

    // Talking through the cameras: administrators always, a viewer once
    // given the right. The test camera does not answer: no loudspeaker.
    assert_eq!(account["talk"], false);
    let r = http(addr, "GET", "/api/v1/cameras/jardin/talk", None, &admin).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["allowed"], true);
    assert_eq!(r.body["available"], false);
    assert!(r.body["reason"].is_string());
    let r = http(addr, "GET", "/api/v1/cameras/jardin/talk", None, &voisin).await;
    assert_eq!(r.body["allowed"], false, "{}", r.body);
    let r = http(
        addr,
        "PUT",
        "/api/v1/users/voisin",
        Some(r#"{"talk":true}"#),
        &admin,
    )
    .await;
    assert_eq!(r.status, 204, "{}", r.body);
    let r = http(addr, "GET", "/api/v1/cameras/jardin/talk", None, &voisin).await;
    assert_eq!(r.body["allowed"], true, "right given: {}", r.body);
    let r = http(addr, "GET", "/api/v1/users", None, &admin).await;
    assert!(
        r.body
            .as_array()
            .unwrap()
            .iter()
            .any(|u| u["username"] == "voisin" && u["talk"] == true)
    );
    // Hidden from this account like the camera itself.
    let r = http(addr, "GET", "/api/v1/cameras/garage/talk", None, &voisin).await;
    assert_eq!(r.status, 404);
    // The other camera does not exist for this account, whatever the route.
    for path in [
        "cameras/garage",
        "cameras/garage/recordings?from=0&to=1000",
        "cameras/garage/snapshot",
        "cameras/garage/live",
        "cameras/%67arage",
        "recordings/local/garage/2026-11-03/20261103T101500.000Z.mp4",
        "ai/captures/garage/2026-11-03",
    ] {
        let r = http(addr, "GET", &format!("/api/v1/{path}"), None, &voisin).await;
        assert_eq!(r.status, 404, "{path}: {}", r.body);
    }
    assert_eq!(
        http(addr, "GET", "/api/v1/cameras/jardin", None, &voisin)
            .await
            .status,
        200
    );
    // Basic credentials carry the same limit as a session.
    let basic = "Authorization: Basic dm9pc2luOnZvaXNpbi0xMjM0\r\n"; // voisin:voisin-1234
    assert_eq!(
        http(addr, "GET", "/api/v1/cameras/garage", None, basic)
            .await
            .status,
        404
    );
    assert_eq!(
        http(addr, "GET", "/api/v1/cameras/jardin", None, basic)
            .await
            .status,
        200
    );
    let r = http(addr, "GET", "/api/v1/storage", None, &voisin).await;
    assert!(
        r.body["cameras"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["camera"] == "jardin"),
        "{}",
        r.body["cameras"]
    );

    // Rights changed by the administrator apply at the next request,
    // without logging in again.
    let r = http(
        addr,
        "PUT",
        "/api/v1/users/voisin",
        Some(r#"{"cameras":null}"#),
        &admin,
    )
    .await;
    assert_eq!(r.status, 204, "{}", r.body);
    let r = http(addr, "GET", "/api/v1/cameras", None, &voisin).await;
    assert_eq!(ids(&r).len(), 2, "all cameras again");
    let r = http(
        addr,
        "PUT",
        "/api/v1/users/voisin",
        Some(r#"{"cameras":[]}"#),
        &admin,
    )
    .await;
    assert_eq!(r.status, 204, "{}", r.body);
    let r = http(addr, "GET", "/api/v1/cameras", None, &voisin).await;
    assert!(ids(&r).is_empty(), "no camera");

    // The activity log: logins (a failed one too) and changes, not reads.
    let r = http(
        addr,
        "POST",
        "/api/v1/auth/login",
        Some(r#"{"username":"voisin","password":"mauvais-mot"}"#),
        "",
    )
    .await;
    assert_eq!(r.status, 401);
    let r = http(addr, "PUT", "/api/v1/mqtt", Some("{}"), &voisin).await;
    assert_eq!(r.status, 403);
    assert_eq!(
        http(addr, "GET", "/api/v1/audit", None, &voisin)
            .await
            .status,
        403
    );
    let r = http(addr, "GET", "/api/v1/audit", None, &admin).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let lines: Vec<(String, String, u64)> = r
        .body
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["username"].as_str().unwrap_or("-").to_owned(),
                e["action"].as_str().unwrap().to_owned(),
                e["status"].as_u64().unwrap(),
            )
        })
        .collect();
    let has = |user: &str, action: &str, status: u64| {
        lines
            .iter()
            .any(|(u, a, s)| u == user && a == action && *s == status)
    };
    assert!(has("admin", "login", 200), "{lines:?}");
    assert!(has("admin", "POST /users", 201), "{lines:?}");
    assert!(has("admin", "POST /users", 400), "{lines:?}");
    assert!(has("admin", "PUT /users/voisin", 204), "{lines:?}");
    assert!(has("voisin", "login", 200), "{lines:?}");
    assert!(has("voisin", "login_failed", 401), "{lines:?}");
    assert!(has("voisin", "PUT /mqtt", 403), "{lines:?}");
    assert!(
        lines.iter().all(|(_, a, _)| !a.starts_with("GET ")),
        "reads are not logged: {lines:?}"
    );
    assert_eq!(lines[0].1, "PUT /mqtt", "newest first: {lines:?}");
    // Next page: older than the last line received.
    let r = http(addr, "GET", "/api/v1/audit?limit=2", None, &admin).await;
    let last = r.body.as_array().unwrap()[1]["id"].as_i64().unwrap();
    let r = http(
        addr,
        "GET",
        &format!("/api/v1/audit?limit=2&before={last}"),
        None,
        &admin,
    )
    .await;
    assert!(
        r.body
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["id"].as_i64().unwrap() < last),
        "{}",
        r.body
    );
    nvr.shutdown().await;
}

/// Opens a WebSocket on `path`; `None` when the server answers otherwise
/// than 101 (camera not streaming yet, refused…).
async fn ws_open(addr: SocketAddr, path: &str, cookie: &str) -> Option<TcpStream> {
    let mut s = TcpStream::connect(addr).await.unwrap();
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: test\r\n{cookie}Origin: http://test\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut byte = [0u8; 1];
        if s.read(&mut byte).await.unwrap() == 0 {
            return None;
        }
        head.push(byte[0]);
    }
    head.starts_with(b"HTTP/1.1 101").then_some(s)
}

/// Next frame sent by the server (never masked): opcode and payload; `None`
/// once the connection is closed, or after `wait`.
async fn ws_frame(s: &mut TcpStream, wait: Duration) -> Option<(u8, Vec<u8>)> {
    let read = async {
        let mut h = [0u8; 2];
        s.read_exact(&mut h).await.ok()?;
        let len = match h[1] & 0x7f {
            126 => {
                let mut l = [0u8; 2];
                s.read_exact(&mut l).await.ok()?;
                u64::from(u16::from_be_bytes(l))
            }
            127 => {
                let mut l = [0u8; 8];
                s.read_exact(&mut l).await.ok()?;
                u64::from_be_bytes(l)
            }
            n => u64::from(n),
        };
        let mut payload = vec![0u8; usize::try_from(len).unwrap()];
        s.read_exact(&mut payload).await.ok()?;
        Some((h[0] & 0x0f, payload))
    };
    tokio::time::timeout(wait, read).await.ok().flatten()
}

/// The JSON messages of a state WebSocket received during `period`.
async fn ws_messages(s: &mut TcpStream, period: Duration) -> Vec<serde_json::Value> {
    let end = Instant::now() + period;
    let mut out = Vec::new();
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        match ws_frame(s, left).await {
            Some((1, text)) => out.push(serde_json::from_slice(&text).unwrap()),
            Some(_) => {}
            None => break,
        }
    }
    out
}

/// The long connections follow the rights of the account: the state
/// WebSocket of a viewer limited to one camera never names the other, its
/// live view closes within seconds once the camera is taken from it, and
/// it downloads the extracts of its cameras only.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn long_connections_follow_the_camera_rights() {
    let dir = tempfile::tempdir().unwrap();
    let mut servers = Vec::new();
    for _ in 0..2 {
        let mut cfg = MockServerConfig::new(Fixture::h264());
        // 4x real time: segments every second or so, few frames to read.
        cfg.frame_interval = Duration::from_millis(25);
        servers.push(MockRtspServer::start(cfg).await.unwrap());
    }
    let rec = dir.path().join("rec");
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
            id = "jardin"
            main = {{ url = "{jardin}" }}
            [[cameras]]
            id = "garage"
            main = {{ url = "{garage}" }}
            "#,
            rec = rec.display(),
            jardin = servers[0].url(),
            garage = servers[1].url(),
        ),
    )
    .unwrap();
    let config = Config::load_with_env(&config_path, |_| None).unwrap();
    let nvr = Nvr::start(&config, event_bus(256)).await.unwrap();
    let addr = nvr.web_addr().unwrap();
    let r = http(
        addr,
        "POST",
        "/api/v1/auth/setup",
        Some(r#"{"username":"admin","password":"tres-secret-1"}"#),
        "",
    )
    .await;
    let admin = session_cookie(&r);
    let r = http(
        addr,
        "POST",
        "/api/v1/users",
        Some(
            r#"{"username":"voisin","password":"voisin-1234","role":"viewer","cameras":["jardin"]}"#,
        ),
        &admin,
    )
    .await;
    assert_eq!(r.status, 201, "{}", r.body);
    let r = http(
        addr,
        "POST",
        "/api/v1/auth/login",
        Some(r#"{"username":"voisin","password":"voisin-1234"}"#),
        "",
    )
    .await;
    let voisin = session_cookie(&r);

    // The live view of the viewer, once the camera streams.
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut live = loop {
        if let Some(s) = ws_open(addr, "/api/v1/cameras/jardin/live?stream=main", &voisin).await {
            break s;
        }
        assert!(Instant::now() < deadline, "jardin never streamed");
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    let mut video = false;
    while let Some((op, _)) = ws_frame(&mut live, Duration::from_secs(10)).await {
        if op == 2 {
            video = true;
            break;
        }
    }
    assert!(video, "no video on the live view");

    // The state WebSocket: snapshot and a few seconds of events (both
    // cameras record a segment every second or so).
    let mut state = ws_open(addr, "/api/v1/ws", &voisin)
        .await
        .expect("state socket");
    let messages = ws_messages(&mut state, Duration::from_secs(4)).await;
    let cameras: Vec<&str> = messages
        .iter()
        .filter(|m| m["type"] == "camera")
        .map(|m| m["camera"]["id"].as_str().unwrap())
        .collect();
    assert!(cameras.contains(&"jardin"), "{cameras:?}");
    assert!(
        messages.iter().any(|m| m["type"] == "segment"),
        "segments are pushed: {messages:?}"
    );
    for m in &messages {
        assert!(
            !m.to_string().contains("garage"),
            "the other camera leaked: {m}"
        );
    }
    // The administrator hears of both.
    let mut all = ws_open(addr, "/api/v1/ws", &admin)
        .await
        .expect("admin socket");
    let messages = ws_messages(&mut all, Duration::from_secs(2)).await;
    assert!(messages.iter().any(|m| m.to_string().contains("garage")));

    // Garage instead of jardin: the open live view closes, the state
    // socket gets the new list of cameras.
    let r = http(
        addr,
        "PUT",
        "/api/v1/users/voisin",
        Some(r#"{"cameras":["garage"]}"#),
        &admin,
    )
    .await;
    assert_eq!(r.status, 204, "{}", r.body);
    let changed = Instant::now();
    let closed = loop {
        match ws_frame(&mut live, Duration::from_secs(12)).await {
            Some((8, payload)) => break String::from_utf8_lossy(&payload[2..]).into_owned(),
            Some(_) => {}
            None => panic!("the live view did not close"),
        }
    };
    assert_eq!(closed, "access to this camera withdrawn");
    // Rights are checked every 5 s, but the server first sends the video
    // this test left unread meanwhile (several seconds of it): on a loaded
    // machine, in debug, draining it took 14 then 24 s (release.sh, 24 and
    // 25/11). The bound only catches a view that would never close; the
    // reason above is what proves the rights were applied.
    assert!(
        changed.elapsed() < Duration::from_secs(60),
        "{:?}",
        changed.elapsed()
    );
    let messages = ws_messages(&mut state, Duration::from_secs(7)).await;
    let lists: Vec<&serde_json::Value> =
        messages.iter().filter(|m| m["type"] == "cameras").collect();
    let last = lists.last().expect("new list of cameras");
    let ids: Vec<&str> = last["cameras"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["garage"]);
    assert!(
        ws_open(addr, "/api/v1/cameras/jardin/live?stream=main", &voisin)
            .await
            .is_none(),
        "no new live view of jardin"
    );

    // Extracts: of its cameras only (as if FFmpeg had made them).
    let exports = rec.join(".rustnvr").join("exports");
    std::fs::create_dir_all(&exports).unwrap();
    for camera in ["jardin", "garage"] {
        std::fs::write(
            exports.join(format!("1-{camera}--{camera}_20261103-101500_5s.mp4")),
            b"mp4",
        )
        .unwrap();
    }
    let get = |file: &str, cookie: &str| {
        let path = format!("/api/v1/exports/{file}");
        let cookie = cookie.to_owned();
        async move { http(addr, "GET", &path, None, &cookie).await.status }
    };
    let jardin = "1-jardin--jardin_20261103-101500_5s.mp4";
    let garage = "1-garage--garage_20261103-101500_5s.mp4";
    assert_eq!(get(garage, &voisin).await, 200);
    assert_eq!(get(jardin, &voisin).await, 404);
    assert_eq!(get(jardin, &admin).await, 200);
    nvr.shutdown().await;
}

/// Waits for the close frame of a WebSocket; its reason.
async fn ws_closed(s: &mut TcpStream) -> String {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        assert!(Instant::now() < deadline, "the connection stayed open");
        match ws_frame(s, Duration::from_secs(12)).await {
            Some((8, payload)) => {
                return String::from_utf8_lossy(payload.get(2..).unwrap_or_default()).into_owned();
            }
            Some(_) => {}
            None => panic!("no close frame"),
        }
    }
}

/// Open connections end with what opened them: a token revoked, a session
/// signed out, a password changed; the others go on. A viewer learns
/// neither the known plates nor the cameras hidden from it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn open_connections_end_with_their_credential() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = MockServerConfig::new(Fixture::h264());
    cfg.frame_interval = Duration::from_millis(40);
    let server = MockRtspServer::start(cfg).await.unwrap();
    let config_path = dir.path().join("config.toml");
    let cameras: String = ["jardin", "garage", "salon"]
        .iter()
        .map(|id| {
            format!(
                "[[cameras]]\nid = \"{id}\"\nmain = {{ url = \"{}\" }}\n",
                server.url()
            )
        })
        .collect();
    std::fs::write(
        &config_path,
        format!(
            "[storage]\nrecordings_dir = \"{}\"\n[metrics]\nlog_interval_seconds = 0\n[web]\nlisten = \"127.0.0.1:0\"\nstatic_dir = \"/nonexistent-rustnvr-web\"\n{cameras}",
            dir.path().join("rec").display()
        ),
    )
    .unwrap();
    let config = Config::load_with_env(&config_path, |_| None).unwrap();
    let nvr = Nvr::start(&config, event_bus(256)).await.unwrap();
    let addr = nvr.web_addr().unwrap();
    // Open access, before any account.
    let mut open = ws_open(addr, "/api/v1/ws", "").await.expect("open access");
    let r = http(
        addr,
        "POST",
        "/api/v1/auth/setup",
        Some(r#"{"username":"admin","password":"tres-secret-1"}"#),
        "",
    )
    .await;
    let admin = session_cookie(&r);
    ws_closed(&mut open).await;

    let r = http(
        addr,
        "POST",
        "/api/v1/users",
        Some(r#"{"username":"anne","password":"anne-12345","role":"viewer","cameras":["jardin","garage"]}"#),
        &admin,
    )
    .await;
    assert_eq!(r.status, 201, "{}", r.body);
    let login = || async {
        let r = http(
            addr,
            "POST",
            "/api/v1/auth/login",
            Some(r#"{"username":"anne","password":"anne-12345"}"#),
            "",
        )
        .await;
        session_cookie(&r)
    };
    let (tablet, phone) = (login().await, login().await);
    let r = http(
        addr,
        "POST",
        "/api/v1/auth/tokens",
        Some(r#"{"name":"Script"}"#),
        &tablet,
    )
    .await;
    let id = r.body["id"].as_i64().unwrap();
    let token = format!(
        "Authorization: Bearer {}\r\n",
        r.body["token"].as_str().unwrap()
    );

    // The arrows between the cameras it sees, and no AI settings.
    let links = r#"{"links":[{"from":"jardin","to":"garage","max_delay_s":30,"both_ways":true},
        {"from":"garage","to":"salon","max_delay_s":30,"both_ways":true}]}"#;
    let r = http(
        addr,
        "PUT",
        "/api/v1/journeys/settings",
        Some(links),
        &admin,
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let r = http(addr, "GET", "/api/v1/journeys/settings", None, &tablet).await;
    assert_eq!(r.body["links"].as_array().unwrap().len(), 1, "{}", r.body);
    assert!(!r.body.to_string().contains("salon"), "{}", r.body);
    let r = http(addr, "GET", "/api/v1/journeys/settings", None, &admin).await;
    assert_eq!(r.body["links"].as_array().unwrap().len(), 2);
    for who in [&tablet, &token] {
        assert_eq!(http(addr, "GET", "/api/v1/ai", None, who).await.status, 403);
    }
    assert_eq!(
        http(addr, "GET", "/api/v1/ai", None, &admin).await.status,
        200
    );

    let live = "/api/v1/cameras/jardin/live?stream=main";
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut by_token = loop {
        if let Some(s) = ws_open(addr, live, &token).await {
            break s;
        }
        assert!(Instant::now() < deadline, "jardin never streamed");
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    let mut state_token = ws_open(addr, "/api/v1/ws", &token).await.unwrap();
    let mut by_tablet = ws_open(addr, live, &tablet).await.unwrap();
    let mut by_phone = ws_open(addr, live, &phone).await.unwrap();
    let basic_anne = basic("anne", "anne-12345");
    let mut by_password = ws_open(addr, live, &basic_anne).await.unwrap();

    // The token revoked: its live view and its state socket only.
    let path = format!("/api/v1/auth/tokens/{id}");
    let r = http(addr, "DELETE", &path, None, &tablet).await;
    assert_eq!(r.status, 204);
    assert_eq!(
        ws_closed(&mut by_token).await,
        "access to this camera withdrawn"
    );
    ws_closed(&mut state_token).await;

    // Signed out on the tablet: the phone goes on.
    let r = http(addr, "POST", "/api/v1/auth/logout", None, &tablet).await;
    assert!(r.status < 300, "{}", r.status);
    assert_eq!(
        ws_closed(&mut by_tablet).await,
        "access to this camera withdrawn"
    );
    for (who, s) in [("phone", &mut by_phone), ("password", &mut by_password)] {
        let until = Instant::now() + Duration::from_secs(7);
        while Instant::now() < until {
            let frame = ws_frame(s, Duration::from_secs(10)).await;
            assert!(matches!(frame, Some((op, _)) if op != 8), "{who} closed");
        }
    }

    // The password changed by the administrator: everything else ends.
    let r = http(
        addr,
        "PUT",
        "/api/v1/users/anne",
        Some(r#"{"password":"anne-67890"}"#),
        &admin,
    )
    .await;
    assert_eq!(r.status, 204, "{}", r.body);
    ws_closed(&mut by_phone).await;
    ws_closed(&mut by_password).await;
    nvr.shutdown().await;
}

fn unix_now() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    )
    .unwrap()
}

fn basic(user: &str, password: &str) -> String {
    use base64::Engine as _;
    let b64 = base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"));
    format!("Authorization: Basic {b64}\r\n")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_step_login_and_api_tokens() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.toml");
    std::fs::write(
        &config_path,
        format!(
            "[storage]\nrecordings_dir = \"{}\"\n[metrics]\nlog_interval_seconds = 0\n[web]\nlisten = \"127.0.0.1:0\"\nstatic_dir = \"/nonexistent-rustnvr-web\"\n",
            dir.path().join("rec").display()
        ),
    )
    .unwrap();
    let config = Config::load_with_env(&config_path, |_| None).unwrap();
    let nvr = Nvr::start(&config, event_bus(64)).await.unwrap();
    let addr = nvr.web_addr().unwrap();
    let login = |code: Option<&str>| {
        let body = match code {
            Some(c) => format!(r#"{{"username":"admin","password":"tres-secret-1","code":"{c}"}}"#),
            None => r#"{"username":"admin","password":"tres-secret-1"}"#.to_owned(),
        };
        async move { http(addr, "POST", "/api/v1/auth/login", Some(&body), "").await }
    };
    let r = http(
        addr,
        "POST",
        "/api/v1/auth/setup",
        Some(r#"{"username":"admin","password":"tres-secret-1"}"#),
        "",
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let admin = session_cookie(&r);

    // Turning it on: a secret and its QR code, active once a code confirms it.
    let r = http(addr, "GET", "/api/v1/auth/totp", None, &admin).await;
    assert_eq!(r.body["enabled"].as_bool(), Some(false));
    let r = http(addr, "POST", "/api/v1/auth/totp/setup", None, &admin).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let secret = r.body["secret"].as_str().unwrap().to_owned();
    assert!(r.body["qr_svg"].as_str().unwrap().contains("<svg"));
    assert!(
        r.body["uri"]
            .as_str()
            .unwrap()
            .starts_with("otpauth://totp/RustNVR:admin?")
    );
    let r = http(
        addr,
        "POST",
        "/api/v1/auth/totp/enable",
        Some(r#"{"code":"000000"}"#),
        &admin,
    )
    .await;
    assert_eq!(r.status, 400, "a wrong first code");
    let now = unix_now();
    let code = rustnvr_api::totp::code_at(&secret, now).unwrap();
    let r = http(
        addr,
        "POST",
        "/api/v1/auth/totp/enable",
        Some(&format!(r#"{{"code":"{code}"}}"#)),
        &admin,
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let recovery: Vec<String> = r.body["recovery_codes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(recovery.len(), 10);
    let r = http(addr, "GET", "/api/v1/users", None, &admin).await;
    assert_eq!(r.body[0]["totp"].as_bool(), Some(true));

    // Login: the password alone asks for the code; a code works once.
    assert_eq!(
        login(None).await.body["error"]["code"].as_str(),
        Some("totp_required")
    );
    let next = rustnvr_api::totp::code_at(&secret, now + 30).unwrap();
    let r = login(Some(&next)).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let r = login(Some(&next)).await;
    assert_eq!(
        (r.status, r.body["error"]["code"].as_str()),
        (401, Some("bad_code"))
    );
    // A recovery code, also once (typed with spaces and capitals).
    let typed = recovery[0].to_uppercase().replace('-', " - ");
    assert_eq!(login(Some(&typed)).await.status, 200);
    assert_eq!(login(Some(&recovery[0])).await.status, 401);
    let r = http(addr, "GET", "/api/v1/auth/totp", None, &admin).await;
    assert_eq!(r.body["recovery_codes_left"].as_i64(), Some(9));
    // HTTP Basic with the password is refused for this account.
    let r = http(
        addr,
        "GET",
        "/api/v1/cameras",
        None,
        &basic("admin", "tres-secret-1"),
    )
    .await;
    assert_eq!(r.status, 401);

    // API tokens: shown once, Bearer or as the Basic password.
    let r = http(
        addr,
        "POST",
        "/api/v1/auth/tokens",
        Some(r#"{"name":"Tablette","read_only":true}"#),
        &admin,
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let reading = r.body["token"].as_str().unwrap().to_owned();
    assert!(reading.starts_with("rnvr_"));
    let bearer = format!("Authorization: Bearer {reading}\r\n");
    assert_eq!(
        http(addr, "GET", "/api/v1/cameras", None, &bearer)
            .await
            .status,
        200
    );
    assert_eq!(
        http(
            addr,
            "GET",
            "/api/v1/cameras",
            None,
            &basic("admin", &reading)
        )
        .await
        .status,
        200
    );
    assert_eq!(
        http(
            addr,
            "GET",
            "/api/v1/cameras",
            None,
            &basic("autre", &reading)
        )
        .await
        .status,
        401,
        "a token signs in as its own account only"
    );
    // Read only: nothing changes; no token manages accounts or tokens.
    let wall = r#"{"cameras":[],"columns":2,"focus":true}"#;
    assert_eq!(
        http(addr, "PUT", "/api/v1/wall", Some(wall), &bearer)
            .await
            .status,
        403
    );
    assert_eq!(
        http(addr, "GET", "/api/v1/auth/tokens", None, &bearer)
            .await
            .status,
        403
    );
    // Webhooks: a read-only token sees them without their secrets.
    let hooks = r#"[{"name":"Discord","url":"https://discord.com/api/webhooks/1/s3cret"},
        {"name":"ntfy","url":"https://ntfy.sh/topic-s3cret","kind":"ntfy","token":"tk_s3cret"}]"#;
    let r = http(addr, "PUT", "/api/v1/webhooks", Some(hooks), &admin).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let r = http(addr, "GET", "/api/v1/webhooks", None, &bearer).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(!r.body.to_string().contains("s3cret"), "{}", r.body);
    assert_eq!(r.body[0]["url"].as_str(), Some("https://discord.com/•••"));
    assert_eq!(r.body[0]["kind"].as_str(), Some("discord"));
    assert_eq!(r.body[1]["token"].as_str(), Some("•••"));
    let r = http(addr, "GET", "/api/v1/webhooks", None, &admin).await;
    assert!(
        r.body.to_string().contains("tk_s3cret"),
        "the administrator edits them"
    );
    let r = http(
        addr,
        "POST",
        "/api/v1/auth/tokens",
        Some(r#"{"name":"Script"}"#),
        &admin,
    )
    .await;
    let full = format!(
        "Authorization: Bearer {}\r\n",
        r.body["token"].as_str().unwrap()
    );
    assert_eq!(
        http(addr, "PUT", "/api/v1/wall", Some(wall), &full)
            .await
            .status,
        200
    );
    assert_eq!(
        http(addr, "GET", "/api/v1/users", None, &full).await.status,
        403
    );
    // Faces are biometric: not for a read-only token, even an administrator's.
    for path in [
        "/api/v1/ai/faces/people",
        "/api/v1/ai/faces/people/1",
        "/api/v1/ai/faces/thumb/1",
    ] {
        let r = http(addr, "GET", path, None, &bearer).await;
        assert_eq!(r.status, 403, "{path}: {}", r.body);
        for who in [&full, &admin] {
            let r = http(addr, "GET", path, None, who).await;
            assert_ne!(r.status, 403, "{path}: {}", r.body);
        }
    }
    // A full token manages the webhooks without ever getting their secrets;
    // sent back masked, the stored ones are kept.
    let r = http(addr, "GET", "/api/v1/webhooks", None, &full).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(!r.body.to_string().contains("s3cret"), "{}", r.body);
    let mut masked = r.body.clone();
    masked[0]["enabled"] = false.into();
    masked[1]["name"] = "ntfy maison".into();
    let body = masked.to_string();
    let r = http(addr, "PUT", "/api/v1/webhooks", Some(&body), &full).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(!r.body.to_string().contains("s3cret"), "{}", r.body);
    let r = http(addr, "GET", "/api/v1/webhooks", None, &admin).await;
    assert_eq!(
        r.body[0]["url"].as_str(),
        Some("https://discord.com/api/webhooks/1/s3cret")
    );
    assert_eq!(r.body[0]["enabled"].as_bool(), Some(false));
    assert_eq!(r.body[1]["name"].as_str(), Some("ntfy maison"));
    assert_eq!(
        r.body[1]["url"].as_str(),
        Some("https://ntfy.sh/topic-s3cret")
    );
    assert_eq!(r.body[1]["token"].as_str(), Some("tk_s3cret"));
    // A stored token never follows another address, form or protocol.
    for (key, value) in [
        ("url", "https://ailleurs.example/topic"),
        ("url", "https://ailleurs.example/•••"),
        ("url", "http://ntfy.sh/•••"),
        ("kind", "json"),
    ] {
        let mut hook = masked[1].clone();
        hook[key] = value.into();
        let list = serde_json::Value::Array(vec![hook.clone()]).to_string();
        for (method, path, body) in [
            ("PUT", "/api/v1/webhooks", list),
            ("POST", "/api/v1/webhooks/test", hook.to_string()),
        ] {
            let r = http(addr, method, path, Some(&body), &full).await;
            assert_eq!(r.status, 400, "{path} {key}={value}: {}", r.body);
            assert!(!r.body.to_string().contains("s3cret"), "{}", r.body);
        }
    }
    // Nor does any token take the backups (every password is in them), put
    // one back, or install a version.
    let phrase = r#"{"passphrase":"une-phrase-de-test"}"#;
    let old = r#"{"version":"v2026.12.01"}"#;
    for (method, path, body) in [
        ("POST", "/api/v1/backup", Some(phrase)),
        ("POST", "/api/v1/backup/inspect", Some("{}")),
        ("POST", "/api/v1/backup/restore", Some("{}")),
        ("GET", "/api/v1/backup/auto", None),
        ("POST", "/api/v1/backup/auto/run", None),
        ("POST", "/api/v1/updates/install", Some(old)),
    ] {
        for (who, token) in [("full", &full), ("read-only", &bearer)] {
            let r = http(addr, method, path, body, token).await;
            assert_eq!(r.status, 403, "{who} token on {path}: {}", r.body);
        }
    }
    let r = http(addr, "POST", "/api/v1/backup", Some(phrase), &admin).await;
    assert_eq!(r.status, 200, "the administrator still can");
    // Never back to an older version, even for the administrator.
    let r = http(addr, "POST", "/api/v1/updates/install", Some(old), &admin).await;
    assert_eq!(r.status, 400);
    assert!(r.body.to_string().contains("plus ancienne"), "{}", r.body);
    // Listed without their secret, with their last use; revoked.
    let r = http(addr, "GET", "/api/v1/auth/tokens", None, &admin).await;
    let list = r.body.as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert!(list.iter().all(|t| t.get("token").is_none()));
    let tablet = list.iter().find(|t| t["name"] == "Tablette").unwrap();
    assert!(tablet["last_used_ms"].as_i64().is_some());
    let id = tablet["id"].as_i64().unwrap();
    let r = http(
        addr,
        "DELETE",
        &format!("/api/v1/auth/tokens/{id}"),
        None,
        &admin,
    )
    .await;
    assert_eq!(r.status, 204);
    assert_eq!(
        http(addr, "GET", "/api/v1/cameras", None, &bearer)
            .await
            .status,
        401
    );

    // Off again, with the password.
    let r = http(
        addr,
        "POST",
        "/api/v1/auth/totp/disable",
        Some(r#"{"password":"mauvais-mot"}"#),
        &admin,
    )
    .await;
    assert_eq!(r.status, 403);
    let r = http(
        addr,
        "POST",
        "/api/v1/auth/totp/disable",
        Some(r#"{"password":"tres-secret-1"}"#),
        &admin,
    )
    .await;
    assert_eq!(r.status, 204);
    assert_eq!(login(None).await.status, 200);
    nvr.shutdown().await;
}

/// Logs `user` in; its session cookie.
async fn sign_in(addr: SocketAddr, user: &str, password: &str) -> String {
    let body = format!(r#"{{"username":"{user}","password":"{password}"}}"#);
    let r = http(addr, "POST", "/api/v1/auth/login", Some(&body), "").await;
    assert_eq!(r.status, 200, "{}", r.body);
    session_cookie(&r)
}

/// Creates an API token of the account of `session`; its header.
async fn api_token(addr: SocketAddr, session: &str) -> String {
    let body = r#"{"name":"Home Assistant"}"#;
    let r = http(addr, "POST", "/api/v1/auth/tokens", Some(body), session).await;
    assert_eq!(r.status, 200, "{}", r.body);
    format!(
        "Authorization: Bearer {}\r\n",
        r.body["token"].as_str().unwrap()
    )
}

/// Status of a plain request with these credentials.
async fn access(addr: SocketAddr, credentials: &str) -> u16 {
    http(addr, "GET", "/api/v1/cameras", None, credentials)
        .await
        .status
}

/// A new password, one's own or set by an administrator, revokes the API
/// tokens of that account only, unless asked to keep them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_password_revokes_the_api_tokens() {
    let dir = tempfile::tempdir().unwrap();
    let (nvr, addr, admin, _) = admin_and_viewer(dir.path()).await;
    let r = http(
        addr,
        "POST",
        "/api/v1/users",
        Some(r#"{"username":"anne","password":"anne-pass-1","role":"viewer"}"#),
        &admin,
    )
    .await;
    assert_eq!(r.status, 201, "{}", r.body);
    let admin_token = api_token(addr, &admin).await;
    let anne = sign_in(addr, "anne", "anne-pass-1").await;
    let token = api_token(addr, &anne).await;
    assert_eq!(access(addr, &token).await, 200);

    // A refused change touches nothing.
    let own = "/api/v1/auth/password";
    let wrong = r#"{"current":"mauvais-mot","new":"anne-pass-2"}"#;
    assert_eq!(http(addr, "PUT", own, Some(wrong), &anne).await.status, 403);
    assert_eq!(access(addr, &token).await, 200);

    // Her own password, asking to keep the tokens: the sessions only end.
    let keep = r#"{"current":"anne-pass-1","new":"anne-pass-2","revoke_tokens":false}"#;
    assert_eq!(http(addr, "PUT", own, Some(keep), &anne).await.status, 204);
    assert_eq!(access(addr, &anne).await, 401);
    assert_eq!(access(addr, &token).await, 200);

    // By default, the tokens are revoked.
    let anne = sign_in(addr, "anne", "anne-pass-2").await;
    let default = r#"{"current":"anne-pass-2","new":"anne-pass-3"}"#;
    assert_eq!(
        http(addr, "PUT", own, Some(default), &anne).await.status,
        204
    );
    assert_eq!(access(addr, &token).await, 401);

    // By the administrator. Without a new password no token is touched,
    // even when asked to revoke them.
    let anne = sign_in(addr, "anne", "anne-pass-3").await;
    let token = api_token(addr, &anne).await;
    for (change, expected) in [
        (r#"{"talk":true}"#, 200),
        (r#"{"cameras":null,"revoke_tokens":true}"#, 200),
        (r#"{"role":"viewer"}"#, 200),
        (r#"{"password":"anne-pass-4","revoke_tokens":false}"#, 200),
        (r#"{"password":"anne-pass-5"}"#, 401),
    ] {
        let r = http(addr, "PUT", "/api/v1/users/anne", Some(change), &admin).await;
        assert_eq!(r.status, 204, "{change}: {}", r.body);
        assert_eq!(access(addr, &token).await, expected, "{change}");
    }

    // The other account kept its token and its session throughout.
    assert_eq!(access(addr, &admin_token).await, 200);
    assert_eq!(access(addr, &admin).await, 200);
    nvr.shutdown().await;
}

const PASSWORD: &str = "/api/v1/auth/password";
const TOTP_SETUP: &str = "/api/v1/auth/totp/setup";
const TOTP_ENABLE: &str = "/api/v1/auth/totp/enable";
const TOTP_DISABLE: &str = "/api/v1/auth/totp/disable";

/// Turns the two-step login of `session` on; the status of the answer.
async fn turn_totp_on(addr: SocketAddr, session: &str) -> u16 {
    let r = http(addr, "POST", TOTP_SETUP, None, session).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let secret = r.body["secret"].as_str().unwrap();
    let code = rustnvr_api::totp::code_at(secret, unix_now()).unwrap();
    let body = format!(r#"{{"code":"{code}"}}"#);
    http(addr, "POST", TOTP_ENABLE, Some(&body), session)
        .await
        .status
}

/// A session cannot be used to guess the password of its account: the
/// routes asking for it wait after five wrong ones, all together. The owner
/// still signs in, from the same address too, and changes the password.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_cannot_guess_the_password() {
    let dir = tempfile::tempdir().unwrap();
    let (nvr, addr, _, stolen) = admin_and_viewer(dir.path()).await;
    let wrong_change = r#"{"current":"mauvais-mot","new":"lecteur-456"}"#;
    let right_change = r#"{"current":"lecteur-123","new":"lecteur-456"}"#;
    let wrong = r#"{"password":"mauvais-mot"}"#;
    let right = r#"{"password":"lecteur-123"}"#;

    // Below the limit, the right password works and clears the count.
    for _ in 0..2 {
        for _ in 0..4 {
            let r = http(addr, "POST", TOTP_DISABLE, Some(wrong), &stolen).await;
            assert_eq!(r.status, 403, "{}", r.body);
        }
        let r = http(addr, "POST", TOTP_DISABLE, Some(right), &stolen).await;
        assert_eq!(r.status, 204, "{}", r.body);
    }

    // Five wrong ones over both routes. A right code in between, for a setup
    // the thief started, clears nothing.
    for _ in 0..3 {
        let r = http(addr, "PUT", PASSWORD, Some(wrong_change), &stolen).await;
        assert_eq!(r.status, 403, "{}", r.body);
    }
    assert_eq!(turn_totp_on(addr, &stolen).await, 200);
    for _ in 0..2 {
        let r = http(addr, "POST", TOTP_DISABLE, Some(wrong), &stolen).await;
        assert_eq!(r.status, 403, "{}", r.body);
    }
    for (method, path, body) in [
        ("PUT", PASSWORD, wrong_change),
        ("PUT", PASSWORD, right_change),
        ("POST", TOTP_DISABLE, wrong),
        ("POST", TOTP_DISABLE, right),
    ] {
        let r = http(addr, method, path, Some(body), &stolen).await;
        assert_eq!(r.status, 429, "{path}: {}", r.body);
        assert_eq!(r.body["error"]["code"].as_str(), Some("too_many_attempts"));
    }
    // The session itself is not closed.
    assert_eq!(access(addr, &stolen).await, 200);
    nvr.shutdown().await;
}

/// The change of password alone is limited too, and its lockout touches
/// neither the login nor the other sessions of the account.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_locked_session_does_not_lock_the_owner_out() {
    let dir = tempfile::tempdir().unwrap();
    let (nvr, addr, _, stolen) = admin_and_viewer(dir.path()).await;
    let wrong = r#"{"current":"mauvais-mot","new":"lecteur-456"}"#;
    // Far more than the 20 failures an account may have at the login page.
    for i in 0..30 {
        let r = http(addr, "PUT", PASSWORD, Some(wrong), &stolen).await;
        let expected = if i < 5 { 403 } else { 429 };
        assert_eq!(r.status, expected, "attempt {i}: {}", r.body);
    }
    // Login page and Basic, from this same address.
    let owner = sign_in(addr, "lecteur", "lecteur-123").await;
    assert_eq!(access(addr, &basic("lecteur", "lecteur-123")).await, 200);
    // Signing in did not free the locked session.
    let right = r#"{"current":"lecteur-123","new":"lecteur-456"}"#;
    let r = http(addr, "PUT", PASSWORD, Some(right), &stolen).await;
    assert_eq!(r.status, 429, "{}", r.body);
    // The owner changes the password, which ends the stolen session.
    let r = http(addr, "PUT", PASSWORD, Some(right), &owner).await;
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(access(addr, &stolen).await, 401);
    nvr.shutdown().await;
}

/// A right password given to these routes does not clear the failures of
/// the login page.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn own_checks_do_not_reset_the_login_count() {
    let dir = tempfile::tempdir().unwrap();
    let (nvr, addr, _, viewer) = admin_and_viewer(dir.path()).await;
    let guess = r#"{"username":"admin","password":"devine"}"#;
    let login = "/api/v1/auth/login";
    for _ in 0..5 {
        let right = r#"{"password":"lecteur-123"}"#;
        let r = http(addr, "POST", TOTP_DISABLE, Some(right), &viewer).await;
        assert_eq!(r.status, 204, "{}", r.body);
        let r = http(addr, "POST", login, Some(guess), "").await;
        assert_eq!(r.status, 401, "{}", r.body);
    }
    let r = http(addr, "POST", login, Some(guess), "").await;
    assert_eq!(r.status, 429, "{}", r.body);
    nvr.shutdown().await;
}

/// The first code of a two-step setup is limited, on its own counter.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wrong_setup_codes_are_limited() {
    let dir = tempfile::tempdir().unwrap();
    let (nvr, addr, _, viewer) = admin_and_viewer(dir.path()).await;
    let r = http(addr, "POST", TOTP_SETUP, None, &viewer).await;
    assert_eq!(r.status, 200, "{}", r.body);
    // Never a valid code: five digits.
    let wrong = r#"{"code":"00000"}"#;
    for _ in 0..5 {
        let r = http(addr, "POST", TOTP_ENABLE, Some(wrong), &viewer).await;
        assert_eq!(r.status, 400, "{}", r.body);
    }
    let r = http(addr, "POST", TOTP_ENABLE, Some(wrong), &viewer).await;
    assert_eq!(r.status, 429, "{}", r.body);
    // A new setup does not start the count again, its right code included.
    assert_eq!(turn_totp_on(addr, &viewer).await, 429);
    // The password is counted apart.
    let right = r#"{"password":"lecteur-123"}"#;
    let r = http(addr, "POST", TOTP_DISABLE, Some(right), &viewer).await;
    assert_eq!(r.status, 204, "{}", r.body);
    nvr.shutdown().await;
}

/// Attempts sent all at once are counted before the slow password hash:
/// exactly five are checked.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn parallel_guesses_do_not_pass_the_limit() {
    let dir = tempfile::tempdir().unwrap();
    let (nvr, addr, admin, viewer) = admin_and_viewer(dir.path()).await;
    for (method, path, body, session) in [
        (
            "PUT",
            PASSWORD,
            r#"{"current":"mauvais-mot","new":"lecteur-456"}"#,
            viewer,
        ),
        ("POST", TOTP_DISABLE, r#"{"password":"mauvais-mot"}"#, admin),
    ] {
        let mut guesses = tokio::task::JoinSet::new();
        for _ in 0..40 {
            let session = session.clone();
            guesses.spawn(async move { http(addr, method, path, Some(body), &session).await });
        }
        let answers = guesses.join_all().await;
        let count = |status| answers.iter().filter(|r| r.status == status).count();
        assert_eq!((count(403), count(429)), (5, 35), "{path}");
    }
    nvr.shutdown().await;
}

const LOGIN: &str = "/api/v1/auth/login";

/// `count` requests sent all at once; their answers.
async fn at_once(
    count: usize,
    addr: SocketAddr,
    method: &'static str,
    path: &'static str,
    body: Option<&'static str>,
    extra: &str,
) -> Vec<Reply> {
    let mut requests = tokio::task::JoinSet::new();
    for _ in 0..count {
        let extra = extra.to_owned();
        requests.spawn(async move { http(addr, method, path, body, &extra).await });
    }
    requests.join_all().await
}

fn with_status(answers: &[Reply], status: u16) -> usize {
    answers.iter().filter(|r| r.status == status).count()
}

/// Failed logins of the activity log: the attempts really checked.
async fn failures_logged(addr: SocketAddr, admin: &str) -> usize {
    let r = http(addr, "GET", "/api/v1/audit?limit=500", None, admin).await;
    assert_eq!(r.status, 200, "{}", r.body);
    r.body.to_string().matches("\"login_failed\"").count()
}

/// Logins sent all at once are counted before the slow password hash:
/// exactly five are checked, for an account that exists or not.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn parallel_logins_do_not_pass_the_limit() {
    for body in [
        r#"{"username":"admin","password":"mauvais-mot"}"#,
        r#"{"username":"personne","password":"mauvais-mot"}"#,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (nvr, addr, admin, _) = admin_and_viewer(dir.path()).await;
        let answers = at_once(40, addr, "POST", LOGIN, Some(body), "").await;
        assert_eq!(
            (with_status(&answers, 401), with_status(&answers, 429)),
            (5, 35),
            "{body}"
        );
        for r in &answers {
            let expected = match r.status {
                401 => "bad_credentials",
                _ => "too_many_attempts",
            };
            assert_eq!(r.body["error"]["code"].as_str(), Some(expected));
        }
        assert_eq!(failures_logged(addr, &admin).await, 5, "{body}");
        nvr.shutdown().await;
    }
}

/// Basic credentials sent all at once: the counter is read again before each
/// password hash, so only the hashes already started (4 at a time) pass the
/// limit. The same for an account that does not exist.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn parallel_basic_guesses_are_bounded() {
    for user in ["admin", "personne"] {
        let dir = tempfile::tempdir().unwrap();
        let (nvr, addr, admin, _) = admin_and_viewer(dir.path()).await;
        let guess = basic(user, "mauvais-mot");
        let answers = at_once(40, addr, "GET", "/api/v1/cameras", None, &guess).await;
        let checked = with_status(&answers, 401);
        assert!((5..=5 + 3).contains(&checked), "{user}: {checked} checked");
        assert_eq!(with_status(&answers, 429), 40 - checked, "{user}");
        assert_eq!(failures_logged(addr, &admin).await, checked, "{user}");
        // Locked from now on, the login page included.
        let right = basic("admin", "tres-secret-1");
        assert_eq!(access(addr, &right).await, 429);
        let body = r#"{"username":"admin","password":"tres-secret-1"}"#;
        let r = http(addr, "POST", LOGIN, Some(body), "").await;
        assert_eq!(r.status, 429, "{}", r.body);
        nvr.shutdown().await;
    }
}

/// A script sends several requests at once with its right password: none is
/// refused, even one failure away from the limit.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn parallel_right_basic_requests_all_succeed() {
    let dir = tempfile::tempdir().unwrap();
    let (nvr, addr, _, _) = admin_and_viewer(dir.path()).await;
    for _ in 0..4 {
        assert_eq!(access(addr, &basic("admin", "mauvais-mot")).await, 401);
    }
    let right = basic("admin", "tres-secret-1");
    let answers = at_once(20, addr, "GET", "/api/v1/cameras", None, &right).await;
    assert_eq!(with_status(&answers, 200), 20);
    nvr.shutdown().await;
}

/// A right login clears the failures before it, up to the last one allowed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_right_login_clears_four_failures() {
    let dir = tempfile::tempdir().unwrap();
    let (nvr, addr, _, _) = admin_and_viewer(dir.path()).await;
    let wrong = r#"{"username":"admin","password":"mauvais-mot"}"#;
    for _ in 0..3 {
        for _ in 0..4 {
            let r = http(addr, "POST", LOGIN, Some(wrong), "").await;
            assert_eq!(r.status, 401, "{}", r.body);
        }
        sign_in(addr, "admin", "tres-secret-1").await;
    }
    nvr.shutdown().await;
}

/// The password alone, for an account with a two-step login, is a step of
/// the login page: never a failure, but it clears none either. A wrong code
/// is one, also when sent many at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn asking_for_the_code_is_not_a_failure() {
    let dir = tempfile::tempdir().unwrap();
    let (nvr, addr, admin, _) = admin_and_viewer(dir.path()).await;
    let r = http(addr, "POST", TOTP_SETUP, None, &admin).await;
    let secret = r.body["secret"].as_str().unwrap();
    let code = rustnvr_api::totp::code_at(secret, unix_now()).unwrap();
    let body = format!(r#"{{"code":"{code}"}}"#);
    let r = http(addr, "POST", TOTP_ENABLE, Some(&body), &admin).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let recovery = r.body["recovery_codes"].as_array().unwrap().clone();

    let no_code = r#"{"username":"admin","password":"tres-secret-1"}"#;
    let wrong_code = r#"{"username":"admin","password":"tres-secret-1","code":"00000"}"#;
    let error = |r: &Reply| r.body["error"]["code"].as_str().unwrap_or("").to_owned();

    // Both steps, more often than failures are allowed.
    for code in recovery.iter().take(7) {
        let r = http(addr, "POST", LOGIN, Some(no_code), "").await;
        assert_eq!(error(&r), "totp_required", "{}", r.body);
        let body = format!(r#"{{"username":"admin","password":"tres-secret-1","code":{code}}}"#);
        let r = http(addr, "POST", LOGIN, Some(&body), "").await;
        assert_eq!(r.status, 200, "{}", r.body);
    }
    // The first step alone, many times.
    for _ in 0..12 {
        let r = http(addr, "POST", LOGIN, Some(no_code), "").await;
        assert_eq!(error(&r), "totp_required", "{}", r.body);
    }
    // Between wrong codes, it does not clear them.
    for _ in 0..4 {
        let r = http(addr, "POST", LOGIN, Some(wrong_code), "").await;
        assert_eq!(error(&r), "bad_code", "{}", r.body);
        let r = http(addr, "POST", LOGIN, Some(no_code), "").await;
        assert_eq!(error(&r), "totp_required", "{}", r.body);
    }
    // One failure left, whatever the number of codes tried at once.
    let answers = at_once(40, addr, "POST", LOGIN, Some(wrong_code), "").await;
    assert_eq!(
        (with_status(&answers, 401), with_status(&answers, 429)),
        (1, 39)
    );
    let r = http(addr, "POST", LOGIN, Some(no_code), "").await;
    assert_eq!(r.status, 429, "{}", r.body);
    nvr.shutdown().await;
}

/// Leaving before the answer does not make an attempt free.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn logins_cut_short_stay_counted() {
    let dir = tempfile::tempdir().unwrap();
    let (nvr, addr, _, _) = admin_and_viewer(dir.path()).await;
    let body = r#"{"username":"admin","password":"mauvais-mot"}"#;
    let mut open = Vec::new();
    for _ in 0..5 {
        let mut s = TcpStream::connect(addr).await.unwrap();
        let request = format!(
            "POST {LOGIN} HTTP/1.1\r\nHost: test\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        s.write_all(request.as_bytes()).await.unwrap();
        open.push(s);
    }
    // Time for the requests to be read, not necessarily checked.
    tokio::time::sleep(Duration::from_millis(200)).await;
    drop(open);
    let right = r#"{"username":"admin","password":"tres-secret-1"}"#;
    let r = http(addr, "POST", LOGIN, Some(right), "").await;
    assert_eq!(r.status, 429, "{}", r.body);
    nvr.shutdown().await;
}
