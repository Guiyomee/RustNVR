//! The routes of the senders of backups (`/api/v1/vault/{origin}/…`): token,
//! paths, quota, deletions kept while young, with authentication enabled
//! (a code is not an account).
#![allow(clippy::unwrap_used, missing_docs)]

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt as _;
use rustnvr_api::{ApiState, LiveSettings, ReceiverOrigin, VaultReceiver, router};
use rustnvr_core::Secret;
use rustnvr_core::events::event_bus;
use std::sync::Arc;
use tower::ServiceExt as _;

struct Fixture {
    dir: tempfile::TempDir,
    app: axum::Router,
    code: String,
    other: String,
}

fn fixture(quota: Option<u64>, min_keep_days: Option<u32>) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let state: Arc<ApiState> = ApiState::new(
        Vec::new(),
        dir.path().join("rec"),
        event_bus(8),
        // An account is required everywhere else.
        Some(("admin".to_owned(), Secret::new("mot-de-passe-de-test"))),
        LiveSettings::default(),
    );
    let (code, hash) = rustnvr_api::new_code("maison").unwrap();
    let (other, other_hash) = rustnvr_api::new_code("autre").unwrap();
    state.set_vault(Some(VaultReceiver {
        dir: dir.path().join("received"),
        origins: vec![
            ReceiverOrigin {
                id: "maison".to_owned(),
                token_hash: Some(hash),
                quota_bytes: quota,
                min_keep_days,
            },
            ReceiverOrigin {
                id: "autre".to_owned(),
                token_hash: Some(other_hash),
                quota_bytes: None,
                min_keep_days: None,
            },
        ],
    }));
    let app = router(state, &dir.path().join("web"));
    Fixture {
        dir,
        app,
        code,
        other,
    }
}

async fn call(
    f: &Fixture,
    method: &str,
    path: &str,
    code: &str,
    body: &[u8],
) -> (StatusCode, Vec<u8>) {
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {code}"))
        .body(Body::from(body.to_vec()))
        .unwrap();
    let resp = f.app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    (
        status,
        resp.into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
}

const SEGMENT: &str = "videos/jardin/2026-12-31/20261231T101500.000Z.mp4";

#[tokio::test]
async fn files_go_under_the_origin_videos_under_their_camera() {
    let f = fixture(None, None);
    let put = format!("/api/v1/vault/maison/file/{SEGMENT}");
    assert_eq!(
        call(&f, "PUT", &put, &f.code, b"segment").await.0,
        StatusCode::CREATED
    );
    assert_eq!(
        call(
            &f,
            "PUT",
            "/api/v1/vault/maison/file/config/c.rnvrbak",
            &f.code,
            b"c"
        )
        .await
        .0,
        StatusCode::CREATED
    );
    let disk = f
        .dir
        .path()
        .join("received/maison/videos/maison__jardin/2026-12-31/20261231T101500.000Z.mp4");
    assert_eq!(std::fs::read(&disk).unwrap(), b"segment");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(
            std::fs::metadata(&disk).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    // Listed under the names of the sender.
    let (status, body) = call(
        &f,
        "GET",
        "/api/v1/vault/maison/list?prefix=videos/",
        &f.code,
        b"",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let listed: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(listed, serde_json::json!([{ "path": SEGMENT, "bytes": 7 }]));
    let (_, body) = call(&f, "GET", "/api/v1/vault/maison/list?prefix=", &f.code, b"").await;
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&body)
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let (status, body) = call(&f, "GET", &put, &f.code, b"").await;
    assert_eq!(
        (status, body.as_slice()),
        (StatusCode::OK, b"segment".as_slice())
    );
    // Another origin sees nothing of it, even with its own valid code.
    assert_eq!(
        call(&f, "GET", &put, &f.other, b"").await.0,
        StatusCode::UNAUTHORIZED
    );
    let (_, body) = call(&f, "GET", "/api/v1/vault/autre/list?prefix=", &f.other, b"").await;
    assert_eq!(body, b"[]");
    // Escaping paths are refused.
    for bad in [
        "../x",
        "a/../../x",
        "videos/a/b",
        "x.part",
        ".deleted.jsonl",
    ] {
        let (status, _) = call(
            &f,
            "PUT",
            &format!("/api/v1/vault/maison/file/{bad}"),
            &f.code,
            b"x",
        )
        .await;
        assert!(status.is_client_error(), "{bad}: {status}");
    }
    // The code opens no other route, and the administration needs an account.
    assert_eq!(
        call(&f, "GET", "/api/v1/cameras", &f.code, b"").await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(&f, "GET", "/api/v1/vault", &f.code, b"").await.0,
        StatusCode::UNAUTHORIZED
    );
    // Deleted.
    assert_eq!(
        call(&f, "DELETE", &put, &f.code, b"").await.0,
        StatusCode::NO_CONTENT
    );
    assert!(!disk.exists());
    assert_eq!(
        call(&f, "DELETE", &put, &f.code, b"").await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&f, "GET", &put, &f.code, b"").await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn quota_and_deletions_kept_while_young() {
    let f = fixture(Some(10), None);
    let put = |p: &str| format!("/api/v1/vault/maison/file/{p}");
    assert_eq!(
        call(&f, "PUT", &put("a"), &f.code, b"123456").await.0,
        StatusCode::CREATED
    );
    // Beyond the quota: refused, nothing left behind.
    assert_eq!(
        call(&f, "PUT", &put("b"), &f.code, b"123456").await.0,
        StatusCode::INSUFFICIENT_STORAGE
    );
    let root = f.dir.path().join("received/maison");
    assert!(!root.join("b").exists() && !root.join("b.part").exists());
    // Replacing a file counts its new size only.
    assert_eq!(
        call(&f, "PUT", &put("a"), &f.code, b"1234567890").await.0,
        StatusCode::CREATED
    );
    let (_, free) = call(&f, "GET", "/api/v1/vault/maison/free", &f.code, b"").await;
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&free).unwrap()["free_bytes"],
        0
    );
    // A recent segment: kept, the deletion noted.
    let seg = jiff::Timestamp::now()
        .strftime("%Y%m%dT%H%M%S.000Z.mp4")
        .to_string();
    let p = format!("videos/jardin/2026-12-31/{seg}");
    let f2 = fixture(None, Some(30));
    assert_eq!(
        call(&f2, "PUT", &put(&p), &f2.code, b"x").await.0,
        StatusCode::CREATED
    );
    // Written over while kept: refused as the deletion would be.
    assert_eq!(
        call(&f2, "PUT", &put(&p), &f2.code, b"garbage").await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        call(&f2, "DELETE", &put(&p), &f2.code, b"").await.0,
        StatusCode::ACCEPTED
    );
    let root2 = f2.dir.path().join("received/maison");
    assert!(
        root2
            .join(format!("videos/maison__jardin/2026-12-31/{seg}"))
            .is_file()
    );
    let notes = std::fs::read_to_string(root2.join(".deleted.jsonl")).unwrap();
    assert!(notes.contains(&seg), "{notes}");
    // An old one goes at once.
    let old = "videos/jardin/2020-01-01/20200101T000000.000Z.mp4";
    assert_eq!(
        call(&f2, "PUT", &put(old), &f2.code, b"x").await.0,
        StatusCode::CREATED
    );
    assert_eq!(
        call(&f2, "PUT", &put(old), &f2.code, b"y").await.0,
        StatusCode::CREATED
    );
    assert_eq!(
        call(&f2, "DELETE", &put(old), &f2.code, b"").await.0,
        StatusCode::NO_CONTENT
    );
    // The manifest and the events of a day are rewritten by the sender.
    for p in ["rustnvr-backup.json", "events/jardin/2026-12-31.jsonl"] {
        for body in [b"1".as_slice(), b"2"] {
            assert_eq!(
                call(&f2, "PUT", &put(p), &f2.code, body).await.0,
                StatusCode::CREATED,
                "{p}"
            );
        }
    }
    let seg_disk = root2.join(format!("videos/maison__jardin/2026-12-31/{seg}"));
    assert_eq!(std::fs::read(seg_disk).unwrap(), b"x");
}

#[tokio::test]
async fn a_listing_never_leaves_the_folder_of_the_origin() {
    let f = fixture(None, None);
    // Something of the receiver outside the folder of the origin.
    let outside = f.dir.path().join("secret");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("file"), b"x").unwrap();
    let put = format!("/api/v1/vault/maison/file/{SEGMENT}");
    assert_eq!(
        call(&f, "PUT", &put, &f.code, b"segment").await.0,
        StatusCode::CREATED
    );
    for prefix in [
        "videos/jardin/../../../../secret/",
        "videos/jardin/../../../",
        "videos/jardin//",
        "../../secret/",
    ] {
        let (status, body) = call(
            &f,
            "GET",
            &format!("/api/v1/vault/maison/list?prefix={prefix}"),
            &f.code,
            b"",
        )
        .await;
        assert_eq!(
            (status, body.as_slice()),
            (StatusCode::OK, b"[]".as_slice()),
            "{prefix}"
        );
    }
}

#[tokio::test]
async fn receiving_off_is_not_found() {
    let f = fixture(None, None);
    let dir = tempfile::tempdir().unwrap();
    let state: Arc<ApiState> = ApiState::new(
        Vec::new(),
        dir.path().join("rec"),
        event_bus(8),
        None,
        LiveSettings::default(),
    );
    let app = router(state, &dir.path().join("web"));
    let req = Request::builder()
        .uri("/api/v1/vault/maison/list")
        .header(header::AUTHORIZATION, format!("Bearer {}", f.code))
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.oneshot(req).await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
}
