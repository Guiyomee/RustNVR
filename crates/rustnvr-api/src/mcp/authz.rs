//! Who may use which MCP tool.
//!
//! The middleware (`auth::require_auth`) has already authenticated the
//! request, checked its origin and refused tokens on the account routes. Here
//! each tool is weighed against the account: its level (`read` < `act` <
//! `admin`) must not exceed what the account may do (a viewer or a read-only
//! token only reads), nor the highest level chosen in the MCP settings, and it
//! must not be turned off there. Some operations have no tool at all, whatever
//! the level ([`BLACKLIST`]).

use crate::auth::Principal;
use rustnvr_core::config::{McpConfig, McpLevel};

/// Operations that no MCP tool may ever offer, at any level: accounts,
/// passwords, two-step login, tokens, restoring a backup, installing an
/// update, stopping or restarting the system, adding or removing cameras and
/// storage, reading secrets. Kept as names so that a test proves none is
/// registered, and so that a name chosen later cannot slip through.
pub(crate) const BLACKLIST: &[&str] = &[
    "list_users",
    "create_user",
    "update_user",
    "delete_user",
    "change_password",
    "reset_password",
    "setup_totp",
    "enable_totp",
    "disable_totp",
    "remove_user_totp",
    "list_tokens",
    "create_token",
    "delete_token",
    "create_backup",
    "restore_backup",
    "inspect_backup",
    "install_update",
    "restart_system",
    "stop_system",
    "create_camera",
    "update_camera",
    "delete_camera",
    "create_destination",
    "update_destination",
    "delete_destination",
    "get_settings",
    "get_mqtt_settings",
    "set_mqtt_settings",
    "get_webhooks",
    "set_webhooks",
    "get_mcp_settings",
    "set_mcp_settings",
    "get_camera_secrets",
];

/// The most `principal` may do through MCP, before the settings: a viewer
/// account or a read-only token only reads.
pub(crate) fn ceiling(principal: &Principal) -> McpLevel {
    if principal.read_only || !principal.admin() {
        McpLevel::Read
    } else {
        McpLevel::Admin
    }
}

/// The level `principal` gets with `settings`.
pub(crate) fn effective(principal: &Principal, settings: &McpConfig) -> McpLevel {
    ceiling(principal).min(settings.level)
}

/// Whether tool `name` of `level` is offered to `principal` with `settings`.
pub(crate) fn allowed(
    name: &str,
    level: McpLevel,
    principal: &Principal,
    settings: &McpConfig,
) -> bool {
    !BLACKLIST.contains(&name)
        && level <= effective(principal, settings)
        && !settings.disabled_tools.iter().any(|d| d == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn principal(role: &'static str, read_only: bool) -> Principal {
        Principal {
            username: Some("u".into()),
            role,
            cameras: None,
            read_only,
            token: true,
            credential: crate::auth::Credential::default(),
        }
    }

    fn settings(level: McpLevel) -> McpConfig {
        McpConfig {
            enabled: true,
            level,
            ..McpConfig::default()
        }
    }

    #[test]
    fn the_account_and_the_settings_both_cap_the_level() {
        let admin = principal("admin", false);
        let read_only = principal("admin", true);
        let viewer = principal("viewer", false);
        assert_eq!(
            effective(&admin, &settings(McpLevel::Admin)),
            McpLevel::Admin
        );
        assert_eq!(effective(&admin, &settings(McpLevel::Read)), McpLevel::Read);
        assert_eq!(
            effective(&read_only, &settings(McpLevel::Admin)),
            McpLevel::Read
        );
        assert_eq!(
            effective(&viewer, &settings(McpLevel::Admin)),
            McpLevel::Read
        );
        assert!(!allowed(
            "x",
            McpLevel::Act,
            &read_only,
            &settings(McpLevel::Admin)
        ));
        assert!(allowed(
            "x",
            McpLevel::Act,
            &admin,
            &settings(McpLevel::Act)
        ));
        assert!(!allowed(
            "x",
            McpLevel::Admin,
            &admin,
            &settings(McpLevel::Act)
        ));
    }

    #[test]
    fn turned_off_and_blacklisted_tools_stay_closed() {
        let admin = principal("admin", false);
        let mut s = settings(McpLevel::Admin);
        s.disabled_tools = vec!["get_logs".into()];
        assert!(!allowed("get_logs", McpLevel::Admin, &admin, &s));
        for name in BLACKLIST {
            assert!(!allowed(name, McpLevel::Read, &admin, &s), "{name}");
        }
    }
}
