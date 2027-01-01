//! Guards for credential environment variables supplied through the API.
//!
//! The configuration file is written by the machine's owner and is trusted,
//! so it may name any environment variable to hold a secret. Names arriving
//! through the REST API are not trusted: without a guard, a caller could name
//! any server variable (an encryption key, the API token) and have its value
//! read and sent to an address it controls. These checks therefore run only
//! on the API paths; configuration loading is unaffected.
//!
//! Reported by cddu33 (private security report, December 2026).

use rustnvr_api::ControlError;
use rustnvr_core::config::{self, RemoteConfig, ai_key_env_format_ok, is_reserved_secret_env};

/// Validates an object-recognition `api_key_env` name that arrived through the
/// API. It is accepted when it is well formed (begins with the namespaced
/// [`config::AI_KEY_ENV_PREFIX`], so it cannot name a server variable) or,
/// for a legacy name, when `legacy_ok` says it equals the name already stored
/// for the same service address. The server's own secret variables are always
/// refused. The variable's value is never read or logged here.
///
/// Known and accepted: an administrator can still point the recognition
/// address at a server of their choice and have a `RUSTNVR_AI_*` variable's
/// value sent there. That prefix is reserved for recognition keys, so this
/// only ever discloses a key meant for a recognition service, never another
/// server secret.
pub(crate) fn check_ai_key_env_api(name: &str, legacy_ok: bool) -> Result<(), ControlError> {
    let name = name.trim();
    if is_reserved_secret_env(name) {
        return Err(ControlError::Invalid(format!(
            "la variable d'environnement {name:?} est réservée au serveur et ne peut pas \
             servir de clé d'API de reconnaissance d'objets"
        )));
    }
    if ai_key_env_format_ok(name) || legacy_ok {
        return Ok(());
    }
    Err(ControlError::Invalid(format!(
        "la variable d'environnement {name:?} n'est pas autorisée comme clé d'API : son nom \
         doit commencer par « {} » et n'utiliser que des majuscules, des chiffres et « _ »",
        config::AI_KEY_ENV_PREFIX
    )))
}

/// Validates the credential environment variables of a storage destination
/// (`secret_access_key_env` for S3, `password_env` for SFTP) supplied through
/// the API. Such a name is accepted only when it equals the one already stored
/// for the same destination (same kind and address); the server's own secret
/// variables, and any other name, are refused. A new destination sets its
/// secret by value from the interface, or names the variable in `config.toml`.
/// This never reads the variable's value.
pub(crate) fn check_remote_secret_env_api(
    remote: &RemoteConfig,
    previous: Option<&RemoteConfig>,
) -> Result<(), ControlError> {
    let refuse = |name: &str, field: &str| {
        Err(ControlError::Invalid(format!(
            "la variable d'environnement {name:?} ({field}) ne peut pas être définie depuis \
             l'interface pour ce point de stockage : indiquez le secret directement, ou \
             renseignez la variable dans config.toml"
        )))
    };
    match remote {
        RemoteConfig::S3(s) => {
            if let Some(name) = env_name(s.secret_access_key_env.as_deref()) {
                let unchanged = matches!(previous, Some(RemoteConfig::S3(p))
                    if p.secret_access_key_env.as_deref() == Some(name)
                        && p.endpoint == s.endpoint
                        && p.region == s.region
                        && p.bucket == s.bucket
                        && p.access_key_id == s.access_key_id);
                if is_reserved_secret_env(name) || !unchanged {
                    return refuse(name, "clé secrète S3");
                }
            }
        }
        RemoteConfig::Sftp(s) => {
            if let Some(name) = env_name(s.password_env.as_deref()) {
                let unchanged = matches!(previous, Some(RemoteConfig::Sftp(p))
                    if p.password_env.as_deref() == Some(name)
                        && p.host == s.host
                        && p.port == s.port
                        && p.username == s.username);
                if is_reserved_secret_env(name) || !unchanged {
                    return refuse(name, "mot de passe SFTP");
                }
            }
        }
    }
    Ok(())
}

/// A non-empty, trimmed environment variable name, if any.
fn env_name(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|n| !n.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustnvr_core::config::{S3Config, SftpConfig};

    #[test]
    fn ai_key_env_accepts_namespaced_and_refuses_the_rest() {
        // A namespaced name is always accepted, even without a stored match.
        assert!(check_ai_key_env_api("RUSTNVR_AI_KEY", false).is_ok());
        assert!(check_ai_key_env_api("RUSTNVR_AI_VISION_KEY", false).is_ok());
        // A legacy name is accepted only with the same stored address.
        assert!(check_ai_key_env_api("RUSTNVR_VISION_KEY", true).is_ok());
        assert!(check_ai_key_env_api("RUSTNVR_VISION_KEY", false).is_err());
        // Server-owned variables are refused even if they match the store.
        for reserved in [
            "RUSTNVR_SECRET_KEY",
            "RUSTNVR_SECRET_KEY_FILE",
            "RUSTNVR_TOKEN",
        ] {
            assert!(check_ai_key_env_api(reserved, true).is_err(), "{reserved}");
        }
        // An arbitrary new name without a stored match is refused.
        assert!(check_ai_key_env_api("HOME", false).is_err());
    }

    fn sftp(host: &str, password_env: Option<&str>) -> RemoteConfig {
        RemoteConfig::Sftp(SftpConfig {
            host: host.into(),
            port: 22,
            username: "user".into(),
            password: None,
            password_env: password_env.map(str::to_owned),
            private_key: None,
            remote_dir: String::new(),
            host_key: None,
        })
    }

    fn s3(bucket: &str, env: Option<&str>) -> RemoteConfig {
        RemoteConfig::S3(S3Config {
            endpoint: None,
            region: "us-east-1".into(),
            bucket: bucket.into(),
            prefix: String::new(),
            access_key_id: "AKIA".into(),
            secret_access_key: None,
            secret_access_key_env: env.map(str::to_owned),
        })
    }

    #[test]
    fn remote_secret_env_only_kept_when_destination_unchanged() {
        // A brand-new destination may not introduce an env-held secret.
        assert!(check_remote_secret_env_api(&sftp("h", Some("SFTP_PW")), None).is_err());
        // The same name with an unchanged destination is kept.
        let stored = sftp("h", Some("SFTP_PW"));
        assert!(check_remote_secret_env_api(&sftp("h", Some("SFTP_PW")), Some(&stored)).is_ok());
        // Changing the address (host) refuses the retained name.
        assert!(
            check_remote_secret_env_api(&sftp("other", Some("SFTP_PW")), Some(&stored)).is_err()
        );
        // A different name is refused even on the same destination.
        assert!(
            check_remote_secret_env_api(&sftp("h", Some("RUSTNVR_SECRET_KEY")), Some(&stored))
                .is_err()
        );
        // No env name (secret given by value) is always fine.
        assert!(check_remote_secret_env_api(&sftp("h", None), None).is_ok());
        // Same rules for S3's secret access key.
        let s3_stored = s3("bucket", Some("S3_SECRET"));
        assert!(
            check_remote_secret_env_api(&s3("bucket", Some("S3_SECRET")), Some(&s3_stored)).is_ok()
        );
        assert!(
            check_remote_secret_env_api(&s3("other", Some("S3_SECRET")), Some(&s3_stored)).is_err()
        );
        assert!(check_remote_secret_env_api(&s3("bucket", Some("S3_SECRET")), None).is_err());
    }
}
