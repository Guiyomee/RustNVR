//! The MCP server through HTTP, with accounts and API tokens: settings,
//! both protocol generations, tool rights by account and level, camera
//! scope, activity log, two-step deletion.
#![allow(clippy::unwrap_used, missing_docs)]

use rustnvr_app::Nvr;
use rustnvr_core::config::{Config, MANAGED_MCP_FILE};
use rustnvr_core::events::event_bus;
use rustnvr_testkit::{Fixture, MockRtspServer, MockServerConfig};
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

struct Reply {
    status: u16,
    headers: String,
    body: Value,
}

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
        body: serde_json::from_str(rest).unwrap_or(Value::Null),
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
    let value = line.split_once(": ").unwrap().1.split(';').next().unwrap();
    format!("Cookie: {value}\r\n")
}

fn bearer(token: &str) -> String {
    format!("Authorization: Bearer {token}\r\n")
}

/// A JSON-RPC request of the earlier protocols.
async fn rpc(addr: SocketAddr, auth: &str, id: u64, method: &str, params: Value) -> Reply {
    let body = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
    http(
        addr,
        "POST",
        "/api/v1/mcp",
        Some(&body.to_string()),
        &format!("{auth}MCP-Protocol-Version: 2025-06-18\r\n"),
    )
    .await
}

/// `tools/call` of the earlier protocols; the result.
async fn call(addr: SocketAddr, auth: &str, tool: &str, arguments: Value) -> Value {
    let r = rpc(
        addr,
        auth,
        9,
        "tools/call",
        json!({ "name": tool, "arguments": arguments }),
    )
    .await;
    assert_eq!(r.status, 200, "{tool}: {}", r.body);
    r.body
}

async fn tool_names(addr: SocketAddr, auth: &str) -> Vec<String> {
    let r = rpc(addr, auth, 2, "tools/list", json!({})).await;
    assert_eq!(r.status, 200, "{}", r.body);
    r.body["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_owned())
        .collect()
}

async fn new_token(addr: SocketAddr, session: &str, read_only: bool) -> String {
    let r = http(
        addr,
        "POST",
        "/api/v1/auth/tokens",
        Some(&json!({ "name": format!("mcp-{read_only}"), "read_only": read_only }).to_string()),
        session,
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    r.body["token"].as_str().unwrap().to_owned()
}

async fn set_mcp(addr: SocketAddr, session: &str, settings: Value) -> Reply {
    http(
        addr,
        "PUT",
        "/api/v1/mcp/settings",
        Some(&settings.to_string()),
        session,
    )
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mcp_tools_follow_the_rights_of_the_account() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = MockServerConfig::new(Fixture::h264());
    cfg.frame_interval = Duration::from_millis(25);
    let camera = MockRtspServer::start(cfg).await.unwrap();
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
            [mcp]
            disabled_tools = ["ancien_outil"]
            [[cameras]]
            id = "jardin"
            main = {{ url = "{url}" }}
            [[cameras]]
            id = "garage"
            main = {{ url = "rtsp://127.0.0.1:1/b" }}
            "#,
            rec = dir.path().join("rec").display(),
            url = camera.url(),
        ),
    )
    .unwrap();
    let config = Config::load_with_env(&config_path, |_| None).unwrap();
    let nvr = Nvr::start(&config, event_bus(256)).await.unwrap();
    let addr = nvr.web_addr().unwrap();

    // No account yet: no MCP, even though the API is open.
    let r = http(addr, "GET", "/api/v1/capabilities", None, "").await;
    assert_eq!(
        (r.body["mcp"].as_bool(), r.body["mcp_available"].as_bool()),
        (Some(false), Some(false))
    );
    let r = rpc(addr, "", 1, "initialize", json!({})).await;
    assert_eq!(r.status, 404, "{}", r.body);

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
    let admin_token = new_token(addr, &admin, false);
    let admin_token = bearer(&admin_token.await);
    let reader_token = bearer(&new_token(addr, &admin, true).await);

    // Turned off: 404 for an account, 401 without one.
    let r = rpc(addr, &admin_token, 1, "initialize", json!({})).await;
    assert_eq!(r.status, 404, "{}", r.body);
    let r = rpc(addr, "", 1, "initialize", json!({})).await;
    assert_eq!(r.status, 401, "{}", r.body);
    let r = http(addr, "GET", "/api/v1/mcp/settings", None, &admin).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["enabled"], false);
    assert_eq!(r.body["available"], true);
    assert_eq!(r.body["disabled_tools"], json!(["ancien_outil"]));
    assert!(r.body["tools"].as_array().unwrap().len() > 20);

    // Settings: checked, refused to tokens, stored in mcp.ui.toml.
    let on =
        |level: &str| json!({ "enabled": true, "level": level, "disabled_tools": ["get_storage"] });
    let r = set_mcp(
        addr,
        &admin,
        json!({ "enabled": true, "level": "act", "disabled_tools": ["nope"] }),
    )
    .await;
    assert_eq!(r.status, 400, "{}", r.body);
    // A name stored before but unknown now (renamed tool, typo in
    // config.toml) is dropped instead of blocking every save.
    let r = set_mcp(
        addr,
        &admin,
        json!({ "enabled": false, "level": "read", "disabled_tools": ["ancien_outil", "get_storage"] }),
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["disabled_tools"], json!(["get_storage"]));
    let r = set_mcp(addr, &admin_token, on("admin")).await;
    assert_eq!(r.status, 403, "{}", r.body);
    let r = set_mcp(addr, &admin, on("act")).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let stored = std::fs::read_to_string(dir.path().join(MANAGED_MCP_FILE)).unwrap();
    assert!(stored.contains("level = \"act\""), "{stored}");
    let r = http(addr, "GET", "/api/v1/capabilities", None, &admin).await;
    assert_eq!(r.body["mcp"], true);

    // Transport: only POST, one message, notifications without answer,
    // never from a page of another site.
    let r = http(addr, "GET", "/api/v1/mcp", None, &admin_token).await;
    assert_eq!(r.status, 405);
    let r = http(addr, "DELETE", "/api/v1/mcp", None, &admin_token).await;
    assert_eq!(r.status, 405);
    let r = http(
        addr,
        "POST",
        "/api/v1/mcp",
        Some(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#),
        &admin_token,
    )
    .await;
    assert_eq!(r.status, 202);
    let r = http(addr, "POST", "/api/v1/mcp", Some("[]"), &admin_token).await;
    assert_eq!(
        (r.status, r.body["error"]["code"].as_i64()),
        (400, Some(-32600))
    );
    let r = http(
        addr,
        "POST",
        "/api/v1/mcp",
        Some(r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#),
        &format!("{admin}Origin: http://evil.example\r\n"),
    )
    .await;
    assert_eq!(r.status, 403, "{}", r.body);

    // Earlier protocols: initialize, then tools/list and tools/call.
    let r = rpc(addr, &admin_token, 1, "initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } })).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(r.body["result"]["serverInfo"]["name"], "rustnvr");
    let r = rpc(
        addr,
        &admin_token,
        1,
        "initialize",
        json!({ "protocolVersion": "1999-01-01" }),
    )
    .await;
    assert_eq!(r.body["result"]["protocolVersion"], "2025-11-25");
    let r = rpc(addr, &admin_token, 3, "ping", json!({})).await;
    assert_eq!(r.body["result"], json!({}));
    let names = tool_names(addr, &admin_token).await;
    assert!(names.contains(&"list_cameras".to_owned()));
    assert!(
        names.contains(&"set_detection_paused".to_owned()),
        "act level"
    );
    assert!(
        !names.contains(&"get_logs".to_owned()),
        "admin level is above act"
    );
    assert!(!names.contains(&"get_storage".to_owned()), "turned off");
    for closed in [
        "create_token",
        "restore_backup",
        "delete_camera",
        "restart_system",
    ] {
        assert!(!names.contains(&closed.to_owned()));
        let r = call(addr, &admin_token, closed, json!({})).await;
        assert_eq!(r["error"]["code"], -32602, "{closed}: {r}");
    }
    let r = call(addr, &admin_token, "get_logs", json!({})).await;
    assert_eq!(r["error"]["code"], -32602, "above the level: as unknown");
    let r = call(addr, &admin_token, "list_cameras", json!({})).await;
    let cameras = &r["result"]["structuredContent"]["cameras"];
    assert_eq!(cameras.as_array().unwrap().len(), 2, "{r}");
    assert_eq!(r["result"]["isError"], false);
    assert_eq!(r["result"]["content"][0]["type"], "text");
    // Not even `rtsp://host:port`, which the REST API gives.
    assert!(!r.to_string().contains("rtsp://"), "no camera address: {r}");

    // The current protocol: version in _meta, repeated in headers.
    let meta = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": { "name": "test", "version": "1" },
        "io.modelcontextprotocol/clientCapabilities": {},
    });
    let modern = |method: &str, params: Value, headers: String| {
        let body = json!({ "jsonrpc": "2.0", "id": 5, "method": method, "params": params });
        let token = admin_token.clone();
        async move {
            http(
                addr,
                "POST",
                "/api/v1/mcp",
                Some(&body.to_string()),
                &format!("{token}{headers}"),
            )
            .await
        }
    };
    let h = |method: &str, name: Option<&str>| {
        let mut h = format!("MCP-Protocol-Version: 2026-07-28\r\nMcp-Method: {method}\r\n");
        if let Some(n) = name {
            h.push_str(&format!("Mcp-Name: {n}\r\n"));
        }
        h
    };
    let r = modern(
        "server/discover",
        json!({ "_meta": meta }),
        h("server/discover", None),
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["result"]["resultType"], "complete");
    assert_eq!(r.body["result"]["supportedVersions"][0], "2026-07-28");
    assert_eq!(
        r.body["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "rustnvr"
    );
    let params = json!({ "name": "list_cameras", "arguments": {}, "_meta": meta });
    let r = modern(
        "tools/call",
        params.clone(),
        h("tools/call", Some("list_cameras")),
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["result"]["resultType"], "complete");
    let r = modern("tools/call", params.clone(), h("tools/call", None)).await;
    assert_eq!(
        (r.status, r.body["error"]["code"].as_i64()),
        (400, Some(-32020))
    );
    let r = modern("tools/call", params, h("tools/list", Some("list_cameras"))).await;
    assert_eq!(
        (r.status, r.body["error"]["code"].as_i64()),
        (400, Some(-32020))
    );
    let mut old = meta.clone();
    old["io.modelcontextprotocol/protocolVersion"] = json!("2030-01-01");
    let r = modern("tools/list", json!({ "_meta": old }), h("tools/list", None)).await;
    assert_eq!(
        (r.status, r.body["error"]["code"].as_i64()),
        (400, Some(-32022))
    );
    let r = modern(
        "tools/list",
        json!({ "_meta": meta }),
        h("tools/list", None),
    )
    .await;
    assert_eq!(r.body["result"]["cacheScope"], "private");
    let r = modern(
        "nothing/here",
        json!({ "_meta": meta }),
        h("nothing/here", None),
    )
    .await;
    assert_eq!(
        (r.status, r.body["error"]["code"].as_i64()),
        (404, Some(-32601))
    );

    // A read-only token only reads, whatever the level.
    let names = tool_names(addr, &reader_token).await;
    assert!(names.contains(&"list_events".to_owned()));
    assert!(!names.contains(&"set_detection_paused".to_owned()));

    // A viewer limited to one camera: the other one does not exist for it.
    let r = http(
        addr,
        "POST",
        "/api/v1/users",
        Some(r#"{"username":"voisin","password":"voisin-1234","role":"viewer","cameras":["jardin"]}"#),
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
    let voisin = bearer(&new_token(addr, &session_cookie(&r), false).await);
    let names = tool_names(addr, &voisin).await;
    assert!(
        !names
            .iter()
            .any(|n| n.starts_with("set_") || n == "export_clip"),
        "{names:?}"
    );
    let r = call(addr, &voisin, "list_cameras", json!({})).await;
    let ids: Vec<_> = r["result"]["structuredContent"]["cameras"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids, ["jardin"]);
    let hidden = call(addr, &voisin, "get_camera", json!({ "camera": "garage" })).await;
    let missing = call(
        addr,
        &voisin,
        "get_camera",
        json!({ "camera": "nulle-part" }),
    )
    .await;
    assert_eq!(hidden["result"]["isError"], true, "{hidden}");
    let text = |r: &Value| {
        r["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .replace("garage", "nulle-part")
    };
    assert_eq!(text(&hidden), text(&missing));
    for (tool, args) in [
        (
            "list_recordings",
            json!({ "camera": "garage", "from": 0, "to": 1000 }),
        ),
        ("list_timelapses", json!({ "camera": "garage" })),
        ("get_snapshot", json!({ "camera": "garage" })),
        ("list_events", json!({ "camera": "garage" })),
    ] {
        let r = call(addr, &voisin, tool, args).await;
        assert_eq!(r["result"]["isError"], true, "{tool}: {r}");
        assert!(text(&r).contains("aucune caméra"), "{tool}: {r}");
    }
    let r = call(addr, &voisin, "list_events", json!({ "plate": "AB123" })).await;
    assert_eq!(
        r["result"]["isError"], true,
        "plates are for the admin level"
    );

    // An act tool writes its line in the activity log; a reading does not.
    let r = call(
        addr,
        &admin_token,
        "set_detection_paused",
        json!({ "paused": true }),
    )
    .await;
    assert_eq!(r["result"]["isError"], false, "{r}");
    call(
        addr,
        &admin_token,
        "set_detection_paused",
        json!({ "paused": false }),
    )
    .await;
    let r = http(addr, "GET", "/api/v1/audit?action=mcp:", None, &admin).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let lines = r.body.as_array().unwrap();
    assert!(
        lines
            .iter()
            .any(|l| l["action"] == "mcp:set_detection_paused"
                && l["status"] == 200
                && l["username"] == "admin"),
        "{lines:?}"
    );
    assert!(lines.iter().all(|l| l["action"] != "mcp:list_cameras"));
    let r = http(addr, "GET", "/api/v1/audit", None, &admin).await;
    assert!(
        r.body
            .as_array()
            .unwrap()
            .iter()
            .all(|l| l["action"] != "POST /mcp"),
        "the endpoint itself is not logged"
    );

    // Admin level: a manual event, then a deletion in two steps.
    assert_eq!(set_mcp(addr, &admin, on("admin")).await.status, 200);
    // The recognition service is never changed by an assistant (its key
    // variable could be sent to another host); the other settings are.
    let r = call(
        addr,
        &admin_token,
        "set_ai_settings",
        json!({ "changes": { "provider": { "type": "deepstack_http", "url": "http://ailleurs.example", "api_key_env": "HOME" } } }),
    )
    .await;
    assert_eq!(r["result"]["isError"], true, "{r}");
    assert!(r.to_string().contains("provider"), "{r}");
    let r = call(addr, &admin_token, "get_ai_settings", json!({})).await;
    assert!(!r.to_string().contains("ailleurs.example"), "{r}");
    // Recognizing faces waits for the user's agreement; the rest does not.
    let faces = json!({ "changes": { "faces": true } });
    let r = call(addr, &admin_token, "set_ai_settings", faces.clone()).await;
    let s = &r["result"]["structuredContent"];
    assert_eq!(s["applied"], false, "{r}");
    assert_eq!(s["needs_confirm"], json!(["faces"]), "{r}");
    let r = call(addr, &admin_token, "get_ai_settings", json!({})).await;
    let s = &r["result"]["structuredContent"];
    assert_eq!(s["settings"]["faces"], false, "not applied: {r}");
    let other = json!({ "changes": { "interval_seconds": 7 } });
    let r = call(addr, &admin_token, "set_ai_settings", other).await;
    let s = &r["result"]["structuredContent"];
    assert_eq!(s["applied"], true, "{r}");
    assert_eq!(s["settings"]["interval_seconds"], 7, "{r}");
    let mut confirmed = faces;
    confirmed["confirm"] = json!(true);
    let r = call(addr, &admin_token, "set_ai_settings", confirmed).await;
    let s = &r["result"]["structuredContent"];
    assert_eq!(s["applied"], true, "{r}");
    assert_eq!(s["settings"]["faces"], true, "{r}");
    let started = Instant::now();
    let event = loop {
        let r = call(
            addr,
            &admin_token,
            "create_manual_event",
            json!({ "camera": "jardin", "seconds": 1 }),
        )
        .await;
        if r["result"]["isError"] == false {
            break r["result"]["structuredContent"]["event_id"]
                .as_str()
                .unwrap()
                .to_owned();
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "camera never online: {r}"
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
    };
    let r = call(
        addr,
        &admin_token,
        "get_event",
        json!({ "event_id": event }),
    )
    .await;
    assert_eq!(
        r["result"]["structuredContent"]["event"]["camera"], "jardin",
        "{r}"
    );
    assert!(
        r["result"]["structuredContent"]["event"]["start_iso"].is_string(),
        "{r}"
    );
    // Let it end (1 s plus the post-roll).
    let finished = Instant::now();
    let matched = loop {
        let r = call(
            addr,
            &admin_token,
            "delete_events",
            json!({ "camera": "jardin" }),
        )
        .await;
        let s = &r["result"]["structuredContent"];
        assert_eq!(s["deleted"], 0, "a preview deletes nothing: {r}");
        assert_eq!(s["confirmed"], false);
        if s["matched"].as_u64().unwrap() > 0 {
            break s["matched"].as_u64().unwrap();
        }
        assert!(
            finished.elapsed() < Duration::from_secs(60),
            "event never ended: {r}"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    let r = call(
        addr,
        &admin_token,
        "get_event",
        json!({ "event_id": event }),
    )
    .await;
    assert_eq!(
        r["result"]["isError"], false,
        "still there after the preview: {r}"
    );
    let r = call(
        addr,
        &admin_token,
        "delete_events",
        json!({ "camera": "jardin", "confirm": true }),
    )
    .await;
    assert_eq!(
        r["result"]["isError"], true,
        "confirm needs the preview's count: {r}"
    );
    let r = call(
        addr,
        &admin_token,
        "delete_events",
        json!({ "camera": "jardin", "confirm": true, "expected": matched + 5 }),
    )
    .await;
    assert_eq!(r["result"]["isError"], true, "{r}");
    let r = call(
        addr,
        &admin_token,
        "get_event",
        json!({ "event_id": event }),
    )
    .await;
    assert_eq!(r["result"]["isError"], false, "nothing deleted yet: {r}");
    let r = call(
        addr,
        &admin_token,
        "delete_events",
        json!({ "camera": "jardin", "confirm": true, "expected": matched }),
    )
    .await;
    assert_eq!(r["result"]["structuredContent"]["deleted"], matched, "{r}");
    let r = call(
        addr,
        &admin_token,
        "get_event",
        json!({ "event_id": event }),
    )
    .await;
    assert_eq!(r["result"]["isError"], true, "deleted: {r}");
    let r = http(
        addr,
        "GET",
        "/api/v1/audit?action=mcp:delete_events",
        None,
        &admin,
    )
    .await;
    assert!(r.body.as_array().unwrap().len() >= 4, "{}", r.body);

    // Motion settings: an ordinary change is made at once; one that would
    // mute notifications waits for the user's agreement.
    let r = call(
        addr,
        &admin_token,
        "update_camera_motion",
        json!({ "camera": "jardin", "changes": { "sensitivity": 40 } }),
    )
    .await;
    assert_eq!(r["result"]["structuredContent"]["applied"], true, "{r}");
    let mute = json!({ "camera": "jardin", "changes": { "mute_notifications": true } });
    let r = call(addr, &admin_token, "update_camera_motion", mute.clone()).await;
    let s = &r["result"]["structuredContent"];
    assert_eq!(s["applied"], false, "{r}");
    assert_eq!(s["needs_confirm"], json!(["mute_notifications"]), "{r}");
    let r = call(
        addr,
        &admin_token,
        "get_camera_motion",
        json!({ "camera": "jardin" }),
    )
    .await;
    let settings = &r["result"]["structuredContent"]["settings"];
    assert_eq!(settings["sensitivity"], 40, "{r}");
    assert_ne!(settings["mute_notifications"], true, "not applied: {r}");
    let mut confirmed = mute;
    confirmed["confirm"] = json!(true);
    let r = call(addr, &admin_token, "update_camera_motion", confirmed).await;
    let s = &r["result"]["structuredContent"];
    assert_eq!(s["applied"], true, "{r}");
    assert_eq!(s["settings"]["mute_notifications"], true, "{r}");

    // A camera added from the interface: the REST API shows its settings to
    // the administrator, the MCP server never its address, URLs or user.
    let r = http(
        addr,
        "POST",
        "/api/v1/cameras",
        Some(r#"{"id":"portail","name":"Portail","main":{"url":"rtsp://127.0.0.1:1/chemin-secret","username":"camuser","password":"s3cret"}}"#),
        &admin,
    )
    .await;
    assert_eq!(r.status, 201, "{}", r.body);
    assert_eq!(r.body["edit"]["username"], "camuser");
    for (tool, arguments) in [
        ("list_cameras", json!({})),
        ("get_camera", json!({ "camera": "portail" })),
        (
            "set_camera_paused",
            json!({ "camera": "portail", "paused": true }),
        ),
    ] {
        let r = call(addr, &admin_token, tool, arguments).await;
        assert_eq!(r["result"]["isError"], false, "{tool}: {r}");
        let text = r.to_string();
        for secret in ["rtsp://", "chemin-secret", "camuser", "s3cret"] {
            assert!(!text.contains(secret), "{tool} gives {secret}: {r}");
        }
    }
    let r = call(addr, &admin_token, "list_cameras", json!({})).await;
    let first = &r["result"]["structuredContent"]["cameras"][0];
    assert!(
        first["status"].is_object() || first["status"].is_string(),
        "{r}"
    );
    assert!(first.get("motion").is_none(), "lists stay short: {r}");

    // The settings survive a restart (read back from mcp.ui.toml).
    let _ = nvr.shutdown().await;
    let config = Config::load_with_env(&config_path, |_| None).unwrap();
    assert!(config.mcp.enabled);
    assert_eq!(config.mcp.disabled_tools, ["get_storage"]);
}
