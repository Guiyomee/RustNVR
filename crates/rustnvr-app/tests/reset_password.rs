//! The `rustnvr reset-password` command: what becomes of the API tokens.
#![allow(clippy::unwrap_used, missing_docs)]

use rustnvr_storage::Database;
use std::path::Path;
use std::process::Command;

/// Runs `rustnvr reset-password` for `anne`; what it prints.
fn reset(config: &Path, extra: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_rustnvr"))
        .args(["reset-password", "--user", "anne", "--config"])
        .arg(config)
        .args(["--password-env", "RUSTNVR_TEST_NEW_PASSWORD"])
        .args(extra)
        .env("RUSTNVR_TEST_NEW_PASSWORD", "nouveau-mot-1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[tokio::test]
async fn reset_password_revokes_the_tokens_unless_told_otherwise() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let config = dir.path().join("config.toml");
    std::fs::write(
        &config,
        format!(
            "[storage]\nrecordings_dir = \"{}\"\ndata_dir = \"{}\"\n",
            dir.path().join("rec").display(),
            data.display()
        ),
    )
    .unwrap();
    let db = Database::open(&data).await.unwrap();
    for (user, token) in [("anne", "ta"), ("bob", "tb")] {
        assert!(db.create_user(user, "old", "viewer", 1).await.unwrap());
        db.create_api_token(user, "Home Assistant", token, true, 2)
            .await
            .unwrap();
    }
    db.create_session("sa", "anne", 2, 100).await.unwrap();

    let printed = reset(&config, &["--keep-tokens"]);
    assert!(printed.contains("API tokens kept: 1"), "{printed}");
    let (hash, role) = db.user_secret("anne").await.unwrap().unwrap();
    assert!(hash != "old" && role == "admin");
    assert_eq!(db.session_user("sa", 50).await.unwrap(), None);
    assert!(db.api_token_user("ta").await.unwrap().is_some());

    let printed = reset(&config, &[]);
    assert!(printed.contains("API tokens revoked: 1"), "{printed}");
    assert_eq!(db.api_token_user("ta").await.unwrap(), None);
    assert!(db.api_token_user("tb").await.unwrap().is_some());
}
