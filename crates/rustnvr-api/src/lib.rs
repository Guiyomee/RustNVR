//! HTTP server of RustNVR: REST API `/api/v1`, WebSocket `/api/v1/ws`,
//! recorded segments, and the static web interface.
//!
//! The API reports only what the backend really does; `GET /api/v1/capabilities`
//! tells the interface which features exist. See `API_CONTRACT.md`.

pub mod dto;
mod gpu;
pub mod hwaccel;
pub mod sysinfo;

mod account;
pub mod auth;
mod backup;
mod bookmarks;
pub mod control;
mod deletion;
mod detection;
mod devices;
mod discovery;
mod event_clips;
mod export;
mod ingress;
pub mod journeys;
mod languages;
mod live;
pub mod logs;
mod mcp;
mod onvif;
mod playback;
pub mod power;
mod preview;
mod protect;
mod ptz;
mod rclone;
mod recordings;
mod replay;
mod restore;
mod routes;
mod self_update;
mod sounds;
mod speech;
mod state;
mod stats;
pub mod storage;
pub(crate) mod talk;
pub mod timelapse;
pub mod tls;
pub mod totp;
pub mod transcode;
mod usage;
mod vault;
pub mod whats_new;
mod ws;

pub use backup::MAX_BACKUP_BYTES;
pub use control::{
    AiModelView, AiProbeInput, AiProbeResult, AiTestObject, AiTestResult, AiView, AutoBackupFile,
    AutoBackupInput, AutoBackupRun, AutoBackupView, BackupActivityCurrent, BackupActivityEntry,
    BackupActivityItem, BackupActivityView, BackupCamera, BackupFile, BackupJobActivity,
    BackupJobStatus, BackupJobView, BackupPreview, BackupRecovery, BackupRestored, BackupsView,
    CameraInput, CaptureDay, CapturePicture, CaptureSelection, CapturesSelected, ControlError,
    CoralView, DestinationInput, EnrollRequest, Enrolled, FaceGroup, FaceRemoval, FaceScanRequest,
    FaceScanResult, IntelChipView, MqttInput, MqttView, NvidiaCardView, NvrControl, Person,
    PersonFace, RcloneAuthorize, RcloneExample, RcloneLogLine, RcloneProvider, RcloneQuestion,
    RcloneRemote, RcloneStep, RcloneTest, RcloneView, RenamePerson, ReplayPicture, ReplayResult,
    RestoreCamera, RestoreCatalog, RestoreDay, RestoreFile, RestoreImages, RestoreOpenInput,
    RestoreProgress, RestoreRunInput, RestoreState, RestoreVideos, RestreamInput, RestreamView,
    Rule321, ScannedFace, SettingsInput, SettingsView, SpeechStatus, StreamInput, VaultCode,
    VaultInput, VaultOriginInput, VaultOriginView, VaultView, VisionModelsInput, VisionModelsView,
    WebhookTestResult,
};
pub use event_clips::EVENT_CLIPS_DIR;
pub use routes::router;
pub use sounds::SoundInfo;
pub use state::{ApiState, CameraEditInfo, CameraSource, DestinationInfo, StreamSource};
pub use transcode::LiveSettings;
pub use vault::{
    ReceiverOrigin, TOMBSTONES, Tombstone, VaultReceiver, file_time_ms, new_code,
    received_camera_id,
};

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::task::JoinHandle;

/// A running HTTP server.
pub struct ApiServer {
    local_addr: SocketAddr,
    state: Arc<ApiState>,
    task: JoinHandle<std::io::Result<()>>,
}

impl ApiServer {
    /// Binds `addr` (bind errors are returned immediately) and starts serving.
    pub async fn start(
        addr: SocketAddr,
        state: Arc<ApiState>,
        static_dir: PathBuf,
    ) -> std::io::Result<Self> {
        Self::start_with_tls(addr, state, static_dir, None).await
    }

    /// Like [`Self::start`], over HTTPS when `tls` is given.
    pub async fn start_with_tls(
        addr: SocketAddr,
        state: Arc<ApiState>,
        static_dir: PathBuf,
        tls: Option<Arc<rustls::ServerConfig>>,
    ) -> std::io::Result<Self> {
        let listener = tokio::net::TcpListener::bind(addr).await?;
        let local_addr = listener.local_addr()?;
        tokio::spawn(state::run_sampler(state.clone()));
        state
            .https
            .store(tls.is_some(), std::sync::atomic::Ordering::Relaxed);
        let app = router(state.clone(), &static_dir);
        let shutdown = state.shutdown.clone();
        let task = tokio::spawn(async move {
            match tls {
                Some(config) => tls::serve(listener, app, config, shutdown).await,
                None => {
                    axum::serve(
                        listener,
                        app.into_make_service_with_connect_info::<SocketAddr>(),
                    )
                    .with_graceful_shutdown(shutdown.cancelled_owned())
                    .await
                }
            }
        });
        Ok(Self {
            local_addr,
            state,
            task,
        })
    }

    /// Address actually bound (useful with port 0).
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Stops or restarts asked from the interface.
    pub fn power_requests(&self) -> tokio::sync::watch::Receiver<Option<power::PowerAction>> {
        self.state.power_requests()
    }

    /// Closes WebSockets, stops accepting requests and waits for in-flight ones.
    pub async fn shutdown(self) {
        self.state.shutdown.cancel();
        match self.task.await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => tracing::warn!(error = %e, "HTTP server error"),
            Err(e) => tracing::warn!(error = %e, "HTTP server task failed"),
        }
    }
}
