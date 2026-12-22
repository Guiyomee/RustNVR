//! MCP server settings entered in the web interface ([`MANAGED_MCP_FILE`],
//! next to the configuration file; it replaces `[mcp]` of the configuration).
//! Written atomically, readable by its owner only.

use rustnvr_core::config::{MANAGED_MCP_FILE, McpConfig};
use serde::Serialize;
use std::fs::OpenOptions;
use std::io::{self, Write as _};
use std::path::Path;

const HEADER: &str = "# Réglages du serveur MCP (assistants IA) saisis dans l'interface web de\n\
# RustNVR (fichier géré automatiquement). Ils remplacent la section [mcp] de config.toml.\n\n";

#[derive(Serialize)]
struct StoredFile<'a> {
    mcp: &'a McpConfig,
}

/// Writes `settings` to `path`.
pub fn save(path: &Path, settings: &McpConfig) -> io::Result<()> {
    let body = toml::to_string(&StoredFile { mcp: settings }).map_err(io::Error::other)?;
    let tmp = path.with_file_name(format!("{MANAGED_MCP_FILE}.tmp"));
    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut f = opts.open(&tmp)?;
    f.write_all(HEADER.as_bytes())?;
    f.write_all(body.as_bytes())?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustnvr_core::config::{Config, McpLevel};

    #[test]
    fn saved_settings_replace_the_configuration_section() {
        let dir = tempfile::tempdir().expect("tmp");
        let config = dir.path().join("config.toml");
        std::fs::write(&config, "[mcp]\nenabled = false\n").expect("write");
        let settings = McpConfig {
            enabled: true,
            level: McpLevel::Act,
            disabled_tools: vec!["get_snapshot".into()],
            max_image_px: 640,
        };
        let path = dir.path().join(MANAGED_MCP_FILE);
        save(&path, &settings).expect("save");
        let loaded = Config::load_with_env(&config, |_| None).expect("load");
        assert_eq!(loaded.mcp, settings);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).expect("meta").permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }
}
