//! `rustnvr` command line.

use anyhow::Context as _;
use clap::{Parser, Subcommand};
use rustnvr_app::Nvr;
use rustnvr_app::logging::{self, LogFormat};
use rustnvr_core::config::{Config, LISTEN_ENV, RtspTransport};
use rustnvr_core::events::event_bus;
use rustnvr_core::{CameraId, RtspTarget, Secret};
use rustnvr_stream::{SessionOptions, probe};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "rustnvr",
    version = rustnvr_core::release_version(),
    about = "Lightweight network video recorder"
)]
struct Cli {
    /// Log format.
    #[arg(long, global = true, value_enum, default_value = "text")]
    log_format: LogFormat,
    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum TransportArg {
    Tcp,
    Udp,
}

#[derive(Subcommand)]
enum Command {
    /// Runs the NVR until SIGINT/SIGTERM.
    Run {
        /// Configuration file.
        #[arg(short, long, default_value = "config.toml")]
        config: PathBuf,
    },
    /// Validates a configuration file and exits.
    CheckConfig {
        /// Configuration file.
        #[arg(short, long, default_value = "config.toml")]
        config: PathBuf,
    },
    /// Tests the connection to a camera: lists its streams and waits for a key frame.
    Probe {
        /// RTSP URL. Prefer --username/--password-env over credentials in the URL.
        #[arg(long, conflicts_with = "camera")]
        url: Option<String>,
        /// User name.
        #[arg(long, requires = "url")]
        username: Option<String>,
        /// Environment variable holding the password (kept out of shell history).
        #[arg(long, requires = "url")]
        password_env: Option<String>,
        /// Probe the main stream of a camera from the configuration file instead.
        #[arg(long)]
        camera: Option<CameraId>,
        /// Configuration file (with --camera).
        #[arg(short, long, default_value = "config.toml")]
        config: PathBuf,
        /// RTP transport (with --url).
        #[arg(long, value_enum, default_value = "tcp")]
        transport: TransportArg,
        /// Timeout per step, and for the first key frame, in seconds.
        #[arg(long, default_value_t = 10)]
        timeout_seconds: u64,
        /// Only DESCRIBE; do not wait for video.
        #[arg(long)]
        no_frame: bool,
    },
    /// Checks that the running RustNVR answers (container health check):
    /// exit status 0 when `GET /api/v1/health` answers on `web.listen`.
    Health {
        /// Configuration file.
        #[arg(short, long, default_value = "config.toml")]
        config: PathBuf,
    },
    /// Repairs segments interrupted by a crash (also done automatically at startup).
    Recover {
        /// Recordings directory.
        #[arg(long)]
        dir: PathBuf,
    },
    /// Sets a new password for an account of the web interface (created if
    /// missing), makes it an administrator, closes its sessions, revokes its
    /// API tokens (unless --keep-tokens) and turns its two-step login off:
    /// access back when the password or the phone is lost. Prints the
    /// password when drawn.
    ResetPassword {
        /// Configuration file (for the data directory).
        #[arg(short, long, default_value = "config.toml")]
        config: PathBuf,
        /// Account.
        #[arg(long, default_value = "admin")]
        user: String,
        /// Environment variable holding the new password; absent: one is
        /// drawn at random and printed.
        #[arg(long)]
        password_env: Option<String>,
        /// Keep the API tokens of the account; without it they are revoked,
        /// and what uses them (Home Assistant, scripts…) needs new ones.
        #[arg(long)]
        keep_tokens: bool,
    },
    /// Stdio bridge to the MCP server of a running RustNVR, for AI
    /// assistants that start local MCP servers (Claude Desktop): one
    /// JSON-RPC message per line on stdin, answers on stdout, logs on stderr.
    Mcp {
        /// Address of RustNVR, e.g. `https://192.168.1.10:8443`.
        #[arg(long)]
        url: String,
        /// Environment variable holding the API token (`rnvr_…`), kept out
        /// of the command line.
        #[arg(long, default_value = "RUSTNVR_TOKEN")]
        token_env: String,
        /// Certificate (PEM) to trust, e.g. RustNVR's self-signed one.
        #[arg(long)]
        ca_file: Option<PathBuf>,
        /// Accept any certificate (self-signed, other name): local network only.
        #[arg(long)]
        insecure: bool,
    },
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    logging::init(cli.log_format);
    match run(cli.command).await {
        Ok(code) => code,
        Err(e) => {
            tracing::error!("{e:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(command: Command) -> anyhow::Result<ExitCode> {
    // The key of the encrypted passwords, before any configuration is read.
    rustnvr_core::sealed::init_from_env().map_err(anyhow::Error::msg)?;
    match command {
        Command::Mcp {
            url,
            token_env,
            ca_file,
            insecure,
        } => {
            let token = std::env::var(&token_env)
                .ok()
                .map(|t| t.trim().to_owned())
                .filter(|t| !t.is_empty())
                .with_context(|| format!("set the API token in ${token_env}"))?;
            let mut bridge =
                rustnvr_app::mcp_bridge::Bridge::new(&url, token, ca_file.as_deref(), insecure)?;
            bridge
                .relay(
                    tokio::io::BufReader::new(tokio::io::stdin()),
                    tokio::io::stdout(),
                )
                .await?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Run { config } => {
            let config = Config::load(&config)?;
            if let Some(file) = &config.config_file {
                let sealed = rustnvr_app::backup::seal_files(file);
                if !sealed.is_empty() {
                    tracing::info!(files = ?sealed, "passwords encrypted with the key of the environment");
                }
            }
            // Returns only when there is nothing to restart for.
            rustnvr_app::nvr::restart_with_intel_driver(&config);
            if config.cameras.is_empty() {
                tracing::warn!("no camera configured");
            }
            // Before anything loads: Intel's graphics compiler (OpenVINO on
            // the chip) installs its own handlers, which must come after
            // these, or stopping RustNVR aborts it.
            let shutdown = shutdown_signal()?;
            let nvr = Nvr::start(&config, event_bus(1024)).await?;
            let asked = tokio::select! {
                () = shutdown => None,
                action = nvr.power_request() => Some(action),
            };
            let clean = nvr.shutdown().await;
            Ok(match asked {
                // Started again by systemd (Restart=on-failure) or Docker.
                Some(rustnvr_api::power::PowerAction::Restart) => {
                    tracing::info!("restarting (asked from the interface)");
                    ExitCode::from(rustnvr_api::power::RESTART_EXIT_CODE)
                }
                // Stays stopped, even after a slow stop (a failure would
                // be started again by systemd).
                Some(rustnvr_api::power::PowerAction::Stop) => ExitCode::SUCCESS,
                None if clean => ExitCode::SUCCESS,
                _ => ExitCode::FAILURE,
            })
        }
        Command::Health { config } => {
            let c = load_for_health(&config)?;
            anyhow::ensure!(
                c.web.enabled,
                "the web server is disabled (web.enabled = false)"
            );
            let url = health_url(&c.web)?;
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(5))
                // Its own (often self-signed) certificate, on this machine.
                .danger_accept_invalid_certs(true)
                .build()?;
            let reply = client
                .get(&url)
                .send()
                .await
                .with_context(|| format!("{url} does not answer"))?;
            anyhow::ensure!(
                reply.status().is_success(),
                "{url} answered {}",
                reply.status()
            );
            println!("ok");
            Ok(ExitCode::SUCCESS)
        }
        Command::CheckConfig { config } => {
            let c = Config::load(&config)?;
            println!(
                "configuration OK: {} camera(s), {} enabled, recordings in {}",
                c.cameras.len(),
                c.cameras.iter().filter(|c| c.enabled).count(),
                c.storage.recordings_dir.display()
            );
            Ok(ExitCode::SUCCESS)
        }
        Command::Probe {
            url,
            username,
            password_env,
            camera,
            config,
            transport,
            timeout_seconds,
            no_frame,
        } => {
            let timeout = Duration::from_secs(timeout_seconds);
            let (target, mut opts) = match (url, camera) {
                (Some(url), _) => {
                    let password = match password_env {
                        Some(var) => {
                            Some(Secret::new(std::env::var(&var).with_context(|| {
                                format!("environment variable {var} not set")
                            })?))
                        }
                        None => None,
                    };
                    let target = RtspTarget::parse(&url, username.as_deref(), password)?;
                    let transport = match transport {
                        TransportArg::Tcp => RtspTransport::Tcp,
                        TransportArg::Udp => RtspTransport::Udp,
                    };
                    (
                        target,
                        SessionOptions {
                            transport,
                            ..SessionOptions::default()
                        },
                    )
                }
                (None, Some(id)) => {
                    let c = Config::load(&config)?;
                    let cam = c
                        .cameras
                        .iter()
                        .find(|c| c.id == id)
                        .with_context(|| format!("camera {id} not found in configuration"))?;
                    if let Some(usb) = &cam.usb {
                        anyhow::bail!(
                            "camera {id} is a USB webcam ({}): nothing to probe in RTSP",
                            usb.device
                        );
                    }
                    let target = cam.main.resolve().map_err(anyhow::Error::msg)?;
                    (target, SessionOptions::from_config(&cam.main))
                }
                (None, None) => anyhow::bail!("give --url or --camera"),
            };
            opts.connect_timeout = timeout;
            opts.stall_timeout = timeout;
            println!("probing {}", target.redacted());
            let report = probe(&target, &opts, !no_frame).await?;
            for (i, s) in report.streams.iter().enumerate() {
                let mark = if Some(i) == report.selected { "*" } else { " " };
                let fps = s.framerate.map(|f| format!(" {f} fps")).unwrap_or_default();
                println!(
                    "{mark} stream {i}: {}/{} clock {} Hz{fps}",
                    s.media, s.encoding, s.clock_rate
                );
            }
            if let Some(tool) = &report.tool {
                println!("  server tool: {tool}");
            }
            match (&report.selected, &report.video) {
                (None, _) => {
                    println!("no H.264/H.265 video stream: this camera cannot be recorded");
                    return Ok(ExitCode::FAILURE);
                }
                (Some(_), Some(v)) => println!(
                    "OK: {} ({}) {}x{}, first key frame after {} ms",
                    v.codec,
                    v.rfc6381_codec,
                    v.width,
                    v.height,
                    v.time_to_key_frame.as_millis()
                ),
                (Some(_), None) => println!("OK: DESCRIBE succeeded (video not requested)"),
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Recover { dir } => {
            let report =
                tokio::task::spawn_blocking(move || rustnvr_recorder::recover_tree(&dir)).await?;
            for p in &report.recovered {
                println!("recovered {}", p.display());
            }
            for p in &report.deleted {
                println!("deleted (no complete fragment) {}", p.display());
            }
            for (p, e) in &report.failed {
                println!("FAILED {}: {e}", p.display());
            }
            Ok(if report.failed.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            })
        }
        Command::ResetPassword {
            config,
            user,
            password_env,
            keep_tokens,
        } => reset_password(&config, &user, password_env.as_deref(), keep_tokens).await,
    }
}

/// Minimum length of a password (as in the web interface).
const MIN_PASSWORD: usize = 8;

/// `rustnvr reset-password`.
async fn reset_password(
    config: &std::path::Path,
    user: &str,
    password_env: Option<&str>,
    keep_tokens: bool,
) -> anyhow::Result<ExitCode> {
    let user = user.trim();
    anyhow::ensure!(!user.is_empty(), "the account name is empty");
    // Only the data directory is needed: missing secrets (cameras, web
    // password) get a stand-in, never used; the optional listen address
    // stays absent.
    let c = Config::load_with_env(config, |v| {
        std::env::var(v).ok().or_else(|| {
            (v != rustnvr_core::config::LISTEN_ENV).then(|| "unused-stand-in".to_owned())
        })
    })?;
    let data_dir = c.storage.data_dir();
    refuse_foreign_owner(&data_dir)?;
    let (password, drawn) = match password_env {
        Some(var) => (
            std::env::var(var).with_context(|| format!("environment variable {var} is not set"))?,
            false,
        ),
        None => (draw_password()?, true),
    };
    anyhow::ensure!(
        password.chars().count() >= MIN_PASSWORD,
        "the password must have at least {MIN_PASSWORD} characters"
    );
    let db = rustnvr_storage::Database::open(&data_dir)
        .await
        .with_context(|| format!("cannot open the database in {}", data_dir.display()))?;
    let to_hash = password.clone();
    let hash = tokio::task::spawn_blocking(move || rustnvr_api::auth::hash_password(&to_hash))
        .await?
        .map_err(anyhow::Error::msg)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    let first_account = db.users().await?.is_empty();
    let tokens = db.api_tokens(user).await?.len();
    let new_password = rustnvr_storage::NewPassword {
        hash: &hash,
        revoke_tokens: !keep_tokens,
    };
    let existed = db
        .update_user(user, Some(new_password), Some("admin"))
        .await?;
    if !existed {
        db.create_user(user, &hash, "admin", now).await?;
        rustnvr_api::whats_new::mark_seen(&db, user).await?;
    }
    // The way back in for someone who lost the phone of the two-step login
    // too: whoever runs this command has the server in hand anyway.
    let had_totp = db.user_totp(user).await?.is_some();
    if had_totp {
        db.set_user_totp(user, None, &[]).await?;
    }
    println!(
        "{} {user:?}: administrator, its sessions closed.",
        if existed {
            "password reset for"
        } else {
            "account created:"
        }
    );
    if tokens > 0 {
        if keep_tokens {
            println!("API tokens kept: {tokens}; they still give access to this account.");
        } else {
            println!(
                "API tokens revoked: {tokens}; what used them (Home Assistant, scripts) needs new ones."
            );
        }
    }
    if had_totp {
        println!("two-step login turned off: turn it on again from the interface.");
    }
    if drawn {
        println!("new password: {password}");
    }
    if first_account {
        println!("RustNVR had no account: restart it to require logging in.");
    }
    Ok(ExitCode::SUCCESS)
}

/// A password of 16 letters and digits (easy to type: no 0/O, 1/l/I).
fn draw_password() -> anyhow::Result<String> {
    use ring::rand::SecureRandom as _;
    const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut bytes = [0u8; 16];
    ring::rand::SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| anyhow::anyhow!("no random source"))?;
    Ok(bytes
        .iter()
        .map(|b| char::from(ALPHABET[usize::from(*b) % ALPHABET.len()]))
        .collect())
}

/// Refuses to run as root on the data of another account: the database
/// files root would create (WAL) could no longer be opened by the service.
fn refuse_foreign_owner(data_dir: &std::path::Path) -> anyhow::Result<()> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt as _;
        let root = std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find_map(|l| l.strip_prefix("Uid:"))
                    .and_then(|v| v.split_whitespace().nth(1).map(|e| e == "0"))
            })
            .unwrap_or(false);
        if root
            && let Ok(meta) = std::fs::metadata(data_dir)
            && meta.uid() != 0
        {
            anyhow::bail!(
                "{} belongs to another account (uid {}): run this command as that account, \
                 for instance: runuser -u rustnvr -- rustnvr reset-password -c <config>",
                data_dir.display(),
                meta.uid()
            );
        }
    }
    let _ = data_dir;
    Ok(())
}

/// Configuration for the health check. Docker runs it beside RustNVR, without
/// the variables its start script exported (`password_env` in the Home
/// Assistant app): a missing one, useless here, does not fail the check.
fn load_for_health(path: &Path) -> Result<Config, rustnvr_core::config::ConfigError> {
    Config::load_with_env(path, |name| {
        let missing = || (name != LISTEN_ENV).then(|| "not-set-for-health".to_owned());
        std::env::var(name).ok().or_else(missing)
    })
}

/// Health check address of the server of `web`: its port on this machine
/// (the loopback address when it listens on every address), over HTTPS when
/// it serves TLS.
fn health_url(web: &rustnvr_core::config::WebConfig) -> anyhow::Result<String> {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
    let addr: SocketAddr = web
        .listen
        .parse()
        .with_context(|| format!("web.listen {:?} is not an address:port", web.listen))?;
    let ip = match addr.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        ip => ip,
    };
    let scheme = if web.tls_self_signed || web.tls_cert.is_some() {
        "https"
    } else {
        "http"
    };
    Ok(format!(
        "{scheme}://{}/api/v1/health",
        SocketAddr::new(ip, addr.port())
    ))
}

/// Installs the SIGTERM and SIGINT (Ctrl-C) handlers at once and returns
/// what waits for one of them.
fn shutdown_signal() -> anyhow::Result<impl std::future::Future<Output = ()>> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).context("cannot install SIGTERM handler")?;
        let mut int = signal(SignalKind::interrupt()).context("cannot install SIGINT handler")?;
        Ok(async move {
            tokio::select! {
                _ = term.recv() => {}
                _ = int.recv() => {}
            }
        })
    }
    #[cfg(not(unix))]
    {
        Ok(async {
            if let Err(e) = tokio::signal::ctrl_c().await {
                tracing::error!(error = %e, "cannot listen for Ctrl-C");
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{health_url, load_for_health};
    use rustnvr_core::config::WebConfig;

    /// The health check of the Home Assistant app does not see the variables
    /// its start script exported.
    #[test]
    fn health_check_without_the_password_variables() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "[storage]\nrecordings_dir = \"/tmp/rec\"\n[web]\nlisten = \"0.0.0.0:8080\"\nusername = \"admin\"\npassword_env = \"RUSTNVR_TEST_NOT_SET_WEB\"\n",
        )
        .expect("config");
        std::fs::write(
            dir.path().join("mqtt.ui.toml"),
            "[mqtt]\nenabled = true\nhost = \"broker\"\nusername = \"u\"\npassword_env = \"RUSTNVR_TEST_NOT_SET_MQTT\"\n",
        )
        .expect("mqtt");
        assert!(rustnvr_core::config::Config::load(&path).is_err());
        let c = load_for_health(&path).expect("loads");
        assert_eq!(
            health_url(&c.web).expect("url"),
            "http://127.0.0.1:8080/api/v1/health"
        );
    }

    #[test]
    fn health_check_address() {
        let web = |listen: &str, tls: bool| WebConfig {
            listen: listen.to_owned(),
            tls_self_signed: tls,
            ..WebConfig::default()
        };
        let url = |w: WebConfig| health_url(&w).expect("url");
        assert_eq!(
            url(web("0.0.0.0:8080", true)),
            "https://127.0.0.1:8080/api/v1/health"
        );
        assert_eq!(
            url(web("[::]:8080", false)),
            "http://[::1]:8080/api/v1/health"
        );
        assert_eq!(
            url(web("192.168.1.5:9000", false)),
            "http://192.168.1.5:9000/api/v1/health"
        );
        assert!(health_url(&web("nvr:8080", false)).is_err());
    }
}
