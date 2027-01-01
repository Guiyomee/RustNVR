//! RustNVR database (SQLite, WAL): detection events and per-camera motion
//! detection settings, plus the event thumbnails stored next to it.
//!
//! Recordings are not indexed here (yet): they are found by scanning the
//! recording directories.
//!
//! Layout of the data directory:
//! - `rustnvr.db` (+ `-wal`, `-shm`): the database;
//! - `thumbnails/<camera>/<event id>.jpg`: event thumbnails.

use rustnvr_core::{CameraId, DetectedObject, DetectionEvent, EventKind, MotionSettings};
use sqlx::Row as _;
use sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions, SqliteRow,
    SqliteSynchronous,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Database errors.
#[derive(Debug, thiserror::Error)]
pub enum DbError {
    /// SQLite error.
    #[error("database: {0}")]
    Sqlx(#[from] sqlx::Error),
    /// Schema migration error.
    #[error("database migration: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    /// File system error (data directory, thumbnails).
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// Stored JSON that cannot be read back.
    #[error("database: invalid stored value: {0}")]
    Json(#[from] serde_json::Error),
}

/// Most events returned by one query.
pub const MAX_EVENTS_PER_QUERY: u32 = 1000;

/// Filter of [`Database::events`].
#[derive(Clone, Debug, Default)]
pub struct EventFilter {
    /// Only this camera.
    pub camera: Option<CameraId>,
    /// Only these cameras (`None`: all of them), for an account that does
    /// not see every camera.
    pub cameras: Option<Vec<String>>,
    /// Events overlapping `[from_ms, to_ms)`.
    pub from_ms: i64,
    /// See `from_ms`.
    pub to_ms: i64,
    /// Most events returned (newest first), capped at [`MAX_EVENTS_PER_QUERY`].
    pub limit: u32,
    /// Only events where one of these objects was recognized (labels).
    pub objects: Option<Vec<String>>,
    /// Only events in one of these zones (motion zones, or the zone of a
    /// recognized object).
    pub zones: Option<Vec<String>>,
    /// Only events with a plate read containing this text (capital letters
    /// and digits only: anything else never matches).
    pub plate: Option<String>,
    /// Only events labelled with this recognized person (exact name).
    pub person: Option<String>,
}

/// What [`Database::delete_event`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventDeletion {
    /// Deleted, with its thumbnail.
    Deleted,
    /// No such event.
    Missing,
    /// Still going on: kept.
    Ongoing,
}

/// The events a bulk deletion takes ([`Database::count_selected_events`],
/// [`Database::delete_selected_events`]): those that **started** in
/// `[from_ms, to_ms)` and match every filter given.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EventSelection {
    /// Only this camera (`None`: all of them).
    pub camera: Option<CameraId>,
    /// Started at or after this time (ms since the Unix epoch).
    pub from_ms: i64,
    /// Started before this time.
    pub to_ms: i64,
    /// Only this kind (`None`: motion and manual).
    pub kind: Option<EventKind>,
    /// Only events where one of these objects was recognized (labels).
    pub objects: Option<Vec<String>>,
    /// Only events in one of these zones (as [`EventFilter::zones`]).
    pub zones: Option<Vec<String>>,
    /// Leave the events where any object was recognized.
    pub keep_recognized: bool,
    /// Only these events (ids), ticked one by one in the interface.
    pub ids: Option<Vec<i64>>,
}

/// How many events of an [`EventSelection`] there are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SelectedEvents {
    /// Finished: deleted, or to be deleted.
    pub finished: u64,
    /// Still going on: never deleted.
    pub ongoing: u64,
}

/// Conditions of an [`EventSelection`], bound as `?1`…`?7` by
/// `bind_selection!`; `end_ms` is left to the caller. A macro, so that the
/// queries stay `&'static str` (`concat!`).
macro_rules! selection_where {
    () => {
        "start_ms >= ?1 AND start_ms < ?2 \
     AND (?3 IS NULL OR camera = ?3) AND (?4 IS NULL OR kind = ?4) \
     AND (?5 IS NULL OR EXISTS (SELECT 1 FROM json_each(events.objects) o \
          WHERE json_extract(o.value, '$.label') IN (SELECT value FROM json_each(?5)) \
          AND json_extract(o.value, '$.parked') IS NOT 1)) \
     AND (?6 IS NULL OR EXISTS (SELECT 1 FROM json_each(events.zones) z \
          WHERE z.value IN (SELECT value FROM json_each(?6))) \
          OR EXISTS (SELECT 1 FROM json_each(events.objects) o \
          WHERE json_extract(o.value, '$.zone') IN (SELECT value FROM json_each(?6)))) \
     AND (?7 = 0 OR NOT EXISTS (SELECT 1 FROM json_each(events.objects) o \
          WHERE json_extract(o.value, '$.parked') IS NOT 1)) \
     AND (?8 IS NULL OR id IN (SELECT value FROM json_each(?8)))"
    };
}

/// The values of `selection_where!`, in order.
struct SelectionParams {
    from_ms: i64,
    to_ms: i64,
    camera: Option<String>,
    kind: Option<&'static str>,
    objects: Option<String>,
    zones: Option<String>,
    keep_recognized: bool,
    ids: Option<String>,
}

impl SelectionParams {
    fn new(s: &EventSelection) -> Result<Self, DbError> {
        Ok(Self {
            from_ms: s.from_ms,
            to_ms: s.to_ms,
            camera: s.camera.as_ref().map(|c| c.as_str().to_owned()),
            kind: s.kind.map(EventKind::as_str),
            objects: s.objects.as_ref().map(serde_json::to_string).transpose()?,
            zones: s.zones.as_ref().map(serde_json::to_string).transpose()?,
            keep_recognized: s.keep_recognized,
            ids: s.ids.as_ref().map(serde_json::to_string).transpose()?,
        })
    }
}

/// Binds the [`SelectionParams`] `$p` to the query `$q` (any query type).
macro_rules! bind_selection {
    ($q:expr, $p:expr) => {
        $q.bind($p.from_ms)
            .bind($p.to_ms)
            .bind($p.camera.as_deref())
            .bind($p.kind)
            .bind($p.objects.as_deref())
            .bind($p.zones.as_deref())
            .bind($p.keep_recognized)
            .bind($p.ids.as_deref())
    };
}

/// A finished recording segment in the index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SegmentRecord {
    /// Storage destination (`local`, …).
    pub destination: String,
    /// Camera identifier.
    pub camera: String,
    /// `YYYY-MM-DD` directory.
    pub day: String,
    /// File name.
    pub file: String,
    /// First frame (ms since the Unix epoch).
    pub start_ms: i64,
    /// End of the last frame.
    pub end_ms: i64,
    /// File size.
    pub bytes: u64,
}

/// Indexed segments of one camera on one destination for one day, summed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SegmentTotal {
    /// Storage destination.
    pub destination: String,
    /// Camera identifier.
    pub camera: String,
    /// `YYYY-MM-DD` directory.
    pub day: String,
    /// Number of segments.
    pub segments: u64,
    /// Their size.
    pub bytes: u64,
    /// Start of the oldest and of the newest one.
    pub oldest_ms: i64,
    /// Start of the newest one.
    pub newest_ms: i64,
}

fn segment_from_row(r: &SqliteRow) -> Result<SegmentRecord, DbError> {
    let bytes: i64 = r.try_get("bytes")?;
    Ok(SegmentRecord {
        destination: r.try_get("destination")?,
        camera: r.try_get("camera")?,
        day: r.try_get("day")?,
        file: r.try_get("file")?,
        start_ms: r.try_get("start_ms")?,
        end_ms: r.try_get("end_ms")?,
        bytes: u64::try_from(bytes).unwrap_or(0),
    })
}

/// A mean and a peak over a minute (or over several, once grouped).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeanPeak {
    /// Mean of the samples.
    pub mean: f64,
    /// Highest sample.
    pub peak: f64,
}

/// Resource use over one minute, for the statistics page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UsageMinute {
    /// Start of the minute (ms since the Unix epoch).
    pub minute_ms: i64,
    /// `""`: the whole server; otherwise a camera id.
    pub scope: String,
    /// Processor, in percent of one core (RustNVR and its FFmpeg for the
    /// server; the processes and threads of the camera otherwise).
    pub cpu: Option<MeanPeak>,
    /// Memory in bytes (same scopes).
    pub mem: Option<MeanPeak>,
    /// Bit rate received from the camera(s), kbit/s.
    pub kbps: Option<MeanPeak>,
    /// Busy share of the graphics chip, percent (server only).
    pub gpu: Option<MeanPeak>,
    /// Processor of the whole machine, percent of all cores (server only).
    pub host_cpu: Option<MeanPeak>,
    /// Memory in use on the machine, bytes (server only).
    pub host_mem: Option<MeanPeak>,
    /// Received by the network interface of the default route, kbit/s
    /// (server only).
    pub net_rx: Option<MeanPeak>,
    /// Sent by that interface, kbit/s (server only).
    pub net_tx: Option<MeanPeak>,
    /// Analyses of the object recognition during the minute.
    pub ai_count: u32,
    /// Their total time, milliseconds.
    pub ai_ms: f64,
}

impl UsageMinute {
    /// The measures in the order of the columns of `usage_minutes`.
    fn measures(&self) -> [Option<MeanPeak>; 8] {
        [
            self.cpu,
            self.mem,
            self.kbps,
            self.gpu,
            self.host_cpu,
            self.host_mem,
            self.net_rx,
            self.net_tx,
        ]
    }
}

fn usage_from_row(r: &SqliteRow) -> Result<UsageMinute, DbError> {
    let pair = |name: &str| -> Result<Option<MeanPeak>, DbError> {
        let mean: Option<f64> = r.try_get(format!("{name}_mean").as_str())?;
        let peak: Option<f64> = r.try_get(format!("{name}_peak").as_str())?;
        Ok(mean.zip(peak).map(|(mean, peak)| MeanPeak { mean, peak }))
    };
    let count: i64 = r.try_get("ai_count")?;
    Ok(UsageMinute {
        minute_ms: r.try_get("minute_ms")?,
        scope: r.try_get("scope")?,
        cpu: pair("cpu")?,
        mem: pair("mem")?,
        kbps: pair("kbps")?,
        gpu: pair("gpu")?,
        host_cpu: pair("host_cpu")?,
        host_mem: pair("host_mem")?,
        net_rx: pair("net_rx")?,
        net_tx: pair("net_tx")?,
        ai_count: u32::try_from(count).unwrap_or(0),
        ai_ms: r.try_get("ai_ms")?,
    })
}

/// A bookmark on the timeline: a moment of a camera with a note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bookmark {
    /// Identifier.
    pub id: i64,
    /// Camera identifier.
    pub camera: String,
    /// The moment (ms since the Unix epoch).
    pub at_ms: i64,
    /// The note typed by the user.
    pub note: String,
    /// Account that added it, if any.
    pub author: Option<String>,
    /// When it was added.
    pub created_ms: i64,
}

impl Bookmark {
    fn from_row(r: &sqlx::sqlite::SqliteRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: r.try_get("id")?,
            camera: r.try_get("camera")?,
            at_ms: r.try_get("at_ms")?,
            note: r.try_get("note")?,
            author: r.try_get("author")?,
            created_ms: r.try_get("created_ms")?,
        })
    }
}

/// A period of recordings kept whatever the retention.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProtectedRange {
    /// Identifier.
    pub id: i64,
    /// Camera identifier.
    pub camera: String,
    /// Start (ms since the Unix epoch).
    pub start_ms: i64,
    /// End (ms since the Unix epoch).
    pub end_ms: i64,
    /// Why it is kept, as typed by the user.
    pub note: String,
    /// When it was protected.
    pub created_ms: i64,
}

fn protected_from_row(r: &SqliteRow) -> Result<ProtectedRange, DbError> {
    Ok(ProtectedRange {
        id: r.try_get("id")?,
        camera: r.try_get("camera")?,
        start_ms: r.try_get("start_ms")?,
        end_ms: r.try_get("end_ms")?,
        note: r.try_get("note")?,
        created_ms: r.try_get("created_ms")?,
    })
}

/// Packs an embedding as a little-endian f32 blob.
fn embedding_to_blob(embedding: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(embedding.len() * 4);
    for v in embedding {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

/// Unpacks a little-endian f32 blob into an embedding (a trailing partial
/// float is ignored).
fn blob_to_embedding(blob: &[u8]) -> Vec<f32> {
    blob.as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

fn face_embedding_from_row(r: &SqliteRow) -> Result<FaceEmbedding, DbError> {
    let blob: Vec<u8> = r.try_get("embedding")?;
    Ok(FaceEmbedding {
        id: r.try_get("id")?,
        person: r.try_get("person")?,
        embedding: blob_to_embedding(&blob),
        thumbnail: r.try_get("thumbnail")?,
        camera: r.try_get("camera")?,
        day: r.try_get("day")?,
        file: r.try_get("file")?,
        at_ms: r.try_get("at_ms")?,
    })
}

/// Gives the events carrying the name of person `?1` the name `?2`, and
/// with `?3` no score. Not when someone else enrolled has the same name: the
/// events may be theirs.
const EVENTS_OF_PERSON_SET: &str = "UPDATE events \
     SET person = ?2, person_score = CASE WHEN ?3 THEN NULL ELSE person_score END \
     WHERE person = (SELECT name FROM face_people WHERE id = ?1) \
       AND NOT EXISTS (SELECT 1 FROM face_people o \
                       WHERE o.id <> ?1 AND o.name = events.person)";

/// An enrolled person of the face recognition (issue #47).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FacePerson {
    /// Identifier.
    pub id: i64,
    /// Name, as typed by the maintainer.
    pub name: String,
    /// When the person was created (ms since the Unix epoch).
    pub created_ms: i64,
    /// How many reference faces the person has.
    pub faces: i64,
    /// The id of one of the person's faces, to show them (its thumbnail is
    /// served by `/ai/faces/thumb/{id}`), if any.
    pub thumbnail_face: Option<i64>,
}

/// One reference face of a person: its embedding and where it came from.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceEmbedding {
    /// Identifier.
    pub id: i64,
    /// The person it belongs to.
    pub person: i64,
    /// The 128-float embedding (SFace), normalized.
    pub embedding: Vec<f32>,
    /// Thumbnail file, relative to the recordings root.
    pub thumbnail: String,
    /// Camera the face came from.
    pub camera: String,
    /// `YYYY-MM-DD` (UTC) of the source picture.
    pub day: String,
    /// File name of the source kept picture.
    pub file: String,
    /// When the source picture was taken (ms since the Unix epoch).
    pub at_ms: i64,
}

/// An account (never its password).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserRecord {
    /// Login name.
    pub username: String,
    /// `admin` or `viewer`.
    pub role: String,
    /// Creation time (ms since the Unix epoch).
    pub created_ms: i64,
    /// Cameras a viewer may see (`None`: all of them).
    pub cameras: Option<Vec<String>>,
    /// The two-step login (TOTP) is on.
    pub totp: bool,
    /// May talk through the cameras (a viewer; administrators always may).
    pub talk: bool,
}

/// An API token of an account (its secret is never kept).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiTokenRecord {
    /// Identifier.
    pub id: i64,
    /// Account the token signs in as.
    pub username: String,
    /// Name given at its creation (the device or script).
    pub name: String,
    /// Reading only, even for an administrator.
    pub read_only: bool,
    /// Creation time (ms since the Unix epoch).
    pub created_ms: i64,
    /// Last use, if any.
    pub last_used_ms: Option<i64>,
}

/// A new password for an account.
#[derive(Clone, Copy)]
pub struct NewPassword<'a> {
    /// Its hash.
    pub hash: &'a str,
    /// Revoke the API tokens of the account too: whoever had the old
    /// password may have created some.
    pub revoke_tokens: bool,
}

/// Who an API token signs in as.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenUser {
    /// Token identifier.
    pub id: i64,
    /// Account.
    pub username: String,
    /// Role of the account.
    pub role: String,
    /// Cameras the account sees (`None`: all of them).
    pub cameras: Option<Vec<String>>,
    /// Reading only.
    pub read_only: bool,
    /// Last use, if any.
    pub last_used_ms: Option<i64>,
}

/// A line of the activity log of the accounts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditEntry {
    /// Identifier, growing with time.
    pub id: i64,
    /// When (ms since the Unix epoch).
    pub at_ms: i64,
    /// Account, when one is known.
    pub username: Option<String>,
    /// Address of the client.
    pub client: String,
    /// `login`, `login_failed`, `logout`, or `METHOD /path` of a request.
    pub action: String,
    /// HTTP status of the answer.
    pub status: u16,
}

/// The `cameras` column of an account: a JSON array, or NULL for all.
fn cameras_from_row(row: &SqliteRow) -> Result<Option<Vec<String>>, DbError> {
    let text: Option<String> = row.try_get("cameras")?;
    Ok(text.map(|t| serde_json::from_str(&t)).transpose()?)
}

/// The database and the thumbnails directory.
#[derive(Clone)]
pub struct Database {
    pool: SqlitePool,
    thumbnails: PathBuf,
}

/// The file of thumbnail `t` (relative to `root`) when it belongs to this
/// server: an absolute path is the picture of a received backup, kept by its
/// folder, never deleted with the event.
fn own_thumbnail(root: &Path, t: &str) -> Option<PathBuf> {
    let p = Path::new(t);
    (!p.is_absolute()).then(|| root.join(p))
}

fn event_from_row(row: &SqliteRow) -> Result<DetectionEvent, DbError> {
    let camera: String = row.try_get("camera")?;
    let zones: String = row.try_get("zones")?;
    let thumbnail: Option<String> = row.try_get("thumbnail")?;
    let score: f64 = row.try_get("score")?;
    let objects: String = row.try_get("objects")?;
    let kind: String = row.try_get("kind")?;
    Ok(DetectionEvent {
        id: row.try_get("id")?,
        // Identifiers were validated when the event was written.
        camera: CameraId::new(camera).map_err(|e| sqlx::Error::Decode(Box::new(e)))?,
        kind: EventKind::from_name(&kind),
        start_ms: row.try_get("start_ms")?,
        end_ms: row.try_get("end_ms")?,
        score: score as f32,
        zones: serde_json::from_str(&zones)?,
        has_thumbnail: thumbnail.is_some(),
        objects: serde_json::from_str(&objects)?,
        journey: row.try_get("journey")?,
        description: row.try_get("description")?,
        person: row.try_get("person")?,
        person_score: row
            .try_get::<Option<f64>, _>("person_score")?
            .map(|s| s as f32),
    })
}

impl Database {
    /// Opens (creating it if needed) the database in `dir`, applies pending
    /// migrations and closes events left open by a crash at their start.
    pub async fn open(dir: &Path) -> Result<Self, DbError> {
        Self::open_after(dir, None).await
    }

    /// [`Self::open`], closing the events left open by a crash at
    /// `last_alive_ms`, the last moment RustNVR was known to run (instead of
    /// their start), when it is after their start.
    pub async fn open_after(dir: &Path, last_alive_ms: Option<i64>) -> Result<Self, DbError> {
        std::fs::create_dir_all(dir)?;
        let options = SqliteConnectOptions::new()
            .filename(dir.join("rustnvr.db"))
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            // WAL + NORMAL: durable except for the last transactions on power loss.
            .synchronous(SqliteSynchronous::Normal)
            // So that deleting a person cascades to their face embeddings.
            .foreign_keys(true)
            .busy_timeout(Duration::from_secs(5));
        // SQLite serializes writes; a few connections are enough for reads.
        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(options)
            .await?;
        sqlx::migrate!("./migrations").run(&pool).await?;
        let db = Self {
            pool,
            thumbnails: dir.join("thumbnails"),
        };
        let closed = sqlx::query(
            "UPDATE events SET end_ms = \
             CASE WHEN ?1 IS NULL OR ?1 < start_ms THEN start_ms ELSE ?1 END \
             WHERE end_ms IS NULL",
        )
        .bind(last_alive_ms)
        .execute(&db.pool)
        .await?
        .rows_affected();
        if closed > 0 {
            tracing::info!(
                events = closed,
                "closed events left open by an interruption"
            );
        }
        Ok(db)
    }

    /// Records the start of an event and returns it with its identifier.
    pub async fn start_event(
        &self,
        camera: &CameraId,
        kind: EventKind,
        start_ms: i64,
        score: f32,
        zones: &[String],
    ) -> Result<DetectionEvent, DbError> {
        let id = sqlx::query(
            "INSERT INTO events (camera, kind, start_ms, score, zones) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(camera.as_str())
        .bind(kind.as_str())
        .bind(start_ms)
        .bind(f64::from(score))
        .bind(serde_json::to_string(zones)?)
        .execute(&self.pool)
        .await?
        .last_insert_rowid();
        Ok(DetectionEvent {
            id,
            camera: camera.clone(),
            kind,
            start_ms,
            end_ms: None,
            score,
            zones: zones.to_vec(),
            has_thumbnail: false,
            objects: Vec::new(),
            journey: None,
            description: None,
            person: None,
            person_score: None,
        })
    }

    /// Stores the objects recognized in the thumbnail of event `id`.
    pub async fn set_objects(&self, id: i64, objects: &[DetectedObject]) -> Result<(), DbError> {
        sqlx::query("UPDATE events SET objects = ? WHERE id = ?")
            .bind(serde_json::to_string(objects)?)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Stores the sentence describing event `id` (`None` removes it).
    pub async fn set_description(&self, id: i64, description: Option<&str>) -> Result<(), DbError> {
        sqlx::query("UPDATE events SET description = ? WHERE id = ?")
            .bind(description)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Stores the person recognized in event `id` by the face recognition, and
    /// the cosine score of the match (`None`, `None` removes any label).
    pub async fn set_person(
        &self,
        id: i64,
        person: Option<&str>,
        score: Option<f32>,
    ) -> Result<(), DbError> {
        sqlx::query("UPDATE events SET person = ?, person_score = ? WHERE id = ?")
            .bind(person)
            .bind(score.map(f64::from))
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Updates the end (or `None` while ongoing), score and zones of an event.
    pub async fn update_event(&self, event: &DetectionEvent) -> Result<(), DbError> {
        sqlx::query("UPDATE events SET end_ms = ?, score = ?, zones = ? WHERE id = ?")
            .bind(event.end_ms)
            .bind(f64::from(event.score))
            .bind(serde_json::to_string(&event.zones)?)
            .bind(event.id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Stores the thumbnail of an event (JPEG).
    pub async fn set_thumbnail(&self, event: &DetectionEvent, jpeg: &[u8]) -> Result<(), DbError> {
        let dir = self.thumbnails.join(event.camera.as_str());
        let name = format!("{}.jpg", event.id);
        let jpeg = jpeg.to_vec();
        let path = dir.join(&name);
        tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            std::fs::create_dir_all(&dir)?;
            std::fs::write(path, jpeg)
        })
        .await
        .map_err(std::io::Error::other)??;
        sqlx::query("UPDATE events SET thumbnail = ? WHERE id = ?")
            .bind(format!("{}/{name}", event.camera.as_str()))
            .bind(event.id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// One event.
    pub async fn event(&self, id: i64) -> Result<Option<DetectionEvent>, DbError> {
        sqlx::query("SELECT * FROM events WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .map(|r| event_from_row(&r))
            .transpose()
    }

    /// Path of the thumbnail of an event, if it has one.
    pub async fn thumbnail_path(&self, id: i64) -> Result<Option<PathBuf>, DbError> {
        let name: Option<Option<String>> =
            sqlx::query_scalar("SELECT thumbnail FROM events WHERE id = ?")
                .bind(id)
                .fetch_optional(&self.pool)
                .await?;
        Ok(name.flatten().map(|n| self.thumbnails.join(n)))
    }

    /// Events overlapping the filter's period, newest first.
    pub async fn events(&self, f: &EventFilter) -> Result<Vec<DetectionEvent>, DbError> {
        let limit = f.limit.clamp(1, MAX_EVENTS_PER_QUERY);
        let cameras = f.cameras.as_ref().map(serde_json::to_string).transpose()?;
        let objects = f.objects.as_ref().map(serde_json::to_string).transpose()?;
        let zones = f.zones.as_ref().map(serde_json::to_string).transpose()?;
        // Letters and digits only, so no LIKE wildcard gets in.
        let plate = f
            .plate
            .as_deref()
            .filter(|p| {
                p.bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            })
            .map(|p| format!("%{p}%"));
        if f.plate.is_some() && plate.is_none() {
            return Ok(Vec::new());
        }
        // An ongoing event (end_ms NULL) overlaps any period after its start.
        let rows = sqlx::query(
            "SELECT * FROM events \
             WHERE (?1 IS NULL OR camera = ?1) AND start_ms < ?3 AND COALESCE(end_ms, ?3) >= ?2 \
             AND (?5 IS NULL OR camera IN (SELECT value FROM json_each(?5))) \
             AND (?6 IS NULL OR EXISTS (SELECT 1 FROM json_each(events.objects) o \
                  WHERE json_extract(o.value, '$.label') IN (SELECT value FROM json_each(?6)) \
                  AND json_extract(o.value, '$.parked') IS NOT 1)) \
             AND (?7 IS NULL OR EXISTS (SELECT 1 FROM json_each(events.zones) z \
                  WHERE z.value IN (SELECT value FROM json_each(?7))) \
                  OR EXISTS (SELECT 1 FROM json_each(events.objects) o \
                  WHERE json_extract(o.value, '$.zone') IN (SELECT value FROM json_each(?7)))) \
             AND (?8 IS NULL OR EXISTS (SELECT 1 FROM json_each(events.objects) o \
                  WHERE json_extract(o.value, '$.plate') LIKE ?8)) \
             AND (?9 IS NULL OR person = ?9) \
             ORDER BY start_ms DESC LIMIT ?4",
        )
        .bind(f.camera.as_ref().map(CameraId::as_str))
        .bind(f.from_ms)
        .bind(f.to_ms)
        .bind(i64::from(limit))
        .bind(cameras)
        .bind(objects)
        .bind(zones)
        .bind(plate)
        .bind(f.person.as_deref())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(event_from_row).collect()
    }

    /// Replaces the events of `camera` that started in `[from_ms, to_ms)`
    /// with `events`, each with the absolute path of its picture: the events
    /// of a day received from another RustNVR. They get identifiers of this
    /// database (journeys are left out: they name events of the sender).
    /// Nothing is published: received events never notify.
    pub async fn replace_received_events(
        &self,
        camera: &CameraId,
        from_ms: i64,
        to_ms: i64,
        events: &[(DetectionEvent, Option<PathBuf>)],
    ) -> Result<u64, DbError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM events WHERE camera = ? AND start_ms >= ? AND start_ms < ?")
            .bind(camera.as_str())
            .bind(from_ms)
            .bind(to_ms)
            .execute(&mut *tx)
            .await?;
        let mut n = 0;
        for (e, picture) in events {
            if e.start_ms < from_ms || e.start_ms >= to_ms {
                continue;
            }
            sqlx::query(
                "INSERT INTO events (camera, kind, start_ms, end_ms, score, zones, objects, thumbnail, description) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(camera.as_str())
            .bind(e.kind.as_str())
            .bind(e.start_ms)
            .bind(e.end_ms.unwrap_or(e.start_ms))
            .bind(f64::from(e.score))
            .bind(serde_json::to_string(&e.zones)?)
            .bind(serde_json::to_string(&e.objects)?)
            .bind(picture.as_ref().and_then(|p| p.to_str()))
            .bind(e.description.as_deref())
            .execute(&mut *tx)
            .await?;
            n += 1;
        }
        tx.commit().await?;
        Ok(n)
    }

    /// Deletes the events that started before `before_ms`, with their
    /// thumbnails; returns how many were deleted.
    pub async fn delete_events_before(&self, before_ms: i64) -> Result<u64, DbError> {
        let thumbnails: Vec<String> = sqlx::query_scalar(
            "SELECT thumbnail FROM events \
             WHERE start_ms < ? AND end_ms IS NOT NULL AND thumbnail IS NOT NULL",
        )
        .bind(before_ms)
        .fetch_all(&self.pool)
        .await?;
        let deleted = sqlx::query("DELETE FROM events WHERE start_ms < ? AND end_ms IS NOT NULL")
            .bind(before_ms)
            .execute(&self.pool)
            .await?
            .rows_affected();
        let root = self.thumbnails.clone();
        tokio::task::spawn_blocking(move || {
            for t in thumbnails {
                if let Some(path) = own_thumbnail(&root, &t) {
                    let _ = std::fs::remove_file(path);
                }
            }
        })
        .await
        .map_err(std::io::Error::other)?;
        Ok(deleted)
    }

    /// Deletes one finished event with its thumbnail. The other events of
    /// its journey stay together: the journey is then named after the first
    /// one left, and is no journey any more with a single event.
    pub async fn delete_event(&self, id: i64) -> Result<EventDeletion, DbError> {
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query("SELECT end_ms, thumbnail, journey FROM events WHERE id = ?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
        let Some(row) = row else {
            return Ok(EventDeletion::Missing);
        };
        let end: Option<i64> = row.try_get("end_ms")?;
        if end.is_none() {
            return Ok(EventDeletion::Ongoing);
        }
        let thumbnail: Option<String> = row.try_get("thumbnail")?;
        let journey: Option<i64> = row.try_get("journey")?;
        sqlx::query("DELETE FROM events WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        if let Some(journey) = journey {
            let left: Vec<i64> =
                sqlx::query_scalar("SELECT id FROM events WHERE journey = ? ORDER BY start_ms, id")
                    .bind(journey)
                    .fetch_all(&mut *tx)
                    .await?;
            let named = (left.len() > 1).then(|| left[0]);
            if named != Some(journey) {
                sqlx::query("UPDATE events SET journey = ? WHERE journey = ?")
                    .bind(named)
                    .bind(journey)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        tx.commit().await?;
        if let Some(path) = thumbnail.and_then(|t| own_thumbnail(&self.thumbnails, &t)) {
            let _ = tokio::fs::remove_file(path).await;
        }
        Ok(EventDeletion::Deleted)
    }

    /// How many events `selection` takes, finished and still going on.
    pub async fn count_selected_events(
        &self,
        selection: &EventSelection,
    ) -> Result<SelectedEvents, DbError> {
        let p = SelectionParams::new(selection)?;
        let sql = concat!(
            "SELECT COALESCE(SUM(end_ms IS NOT NULL), 0), COALESCE(SUM(end_ms IS NULL), 0) \
             FROM events WHERE ",
            selection_where!()
        );
        let (finished, ongoing): (i64, i64) = bind_selection!(sqlx::query_as(sql), p)
            .fetch_one(&self.pool)
            .await?;
        Ok(SelectedEvents {
            finished: u64::try_from(finished).unwrap_or(0),
            ongoing: u64::try_from(ongoing).unwrap_or(0),
        })
    }

    /// Deletes the finished events of `selection` with their thumbnails, in
    /// one transaction; the journeys they were in are renamed as with
    /// [`Database::delete_event`]. How many were deleted.
    pub async fn delete_selected_events(&self, selection: &EventSelection) -> Result<u64, DbError> {
        let p = SelectionParams::new(selection)?;
        let mut tx = self.pool.begin().await?;
        let sql = concat!(
            "SELECT id, thumbnail, journey FROM events WHERE end_ms IS NOT NULL AND ",
            selection_where!()
        );
        let rows = bind_selection!(sqlx::query(sql), p)
            .fetch_all(&mut *tx)
            .await?;
        let mut ids = Vec::with_capacity(rows.len());
        let mut thumbnails = Vec::new();
        let mut journeys = std::collections::BTreeSet::new();
        for row in &rows {
            ids.push(row.try_get::<i64, _>("id")?);
            if let Some(t) = row.try_get::<Option<String>, _>("thumbnail")? {
                thumbnails.push(t);
            }
            if let Some(j) = row.try_get::<Option<i64>, _>("journey")? {
                journeys.insert(j);
            }
        }
        let deleted =
            sqlx::query("DELETE FROM events WHERE id IN (SELECT value FROM json_each(?))")
                .bind(serde_json::to_string(&ids)?)
                .execute(&mut *tx)
                .await?
                .rows_affected();
        for journey in journeys {
            let left: Vec<i64> =
                sqlx::query_scalar("SELECT id FROM events WHERE journey = ? ORDER BY start_ms, id")
                    .bind(journey)
                    .fetch_all(&mut *tx)
                    .await?;
            let named = (left.len() > 1).then(|| left[0]);
            if named != Some(journey) {
                sqlx::query("UPDATE events SET journey = ? WHERE journey = ?")
                    .bind(named)
                    .bind(journey)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        tx.commit().await?;
        let root = self.thumbnails.clone();
        tokio::task::spawn_blocking(move || {
            for t in thumbnails {
                if let Some(path) = own_thumbnail(&root, &t) {
                    let _ = std::fs::remove_file(path);
                }
            }
        })
        .await
        .map_err(std::io::Error::other)?;
        Ok(deleted)
    }

    /// Motion detection settings of every camera that has some.
    pub async fn motion_settings(&self) -> Result<HashMap<String, MotionSettings>, DbError> {
        let rows = sqlx::query("SELECT camera, settings FROM motion_settings")
            .fetch_all(&self.pool)
            .await?;
        let mut out = HashMap::new();
        for r in rows {
            let settings: String = r.try_get("settings")?;
            out.insert(r.try_get("camera")?, serde_json::from_str(&settings)?);
        }
        Ok(out)
    }

    /// Stores the motion detection settings of a camera.
    pub async fn set_motion_settings(
        &self,
        camera: &CameraId,
        settings: &MotionSettings,
    ) -> Result<(), DbError> {
        sqlx::query(
            "INSERT INTO motion_settings (camera, settings) VALUES (?, ?) \
             ON CONFLICT (camera) DO UPDATE SET settings = excluded.settings",
        )
        .bind(camera.as_str())
        .bind(serde_json::to_string(settings)?)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Forgets the motion detection settings of a removed camera.
    pub async fn delete_motion_settings(&self, camera: &CameraId) -> Result<(), DbError> {
        sqlx::query("DELETE FROM motion_settings WHERE camera = ?")
            .bind(camera.as_str())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Every account, by name.
    pub async fn users(&self) -> Result<Vec<UserRecord>, DbError> {
        let rows =
            sqlx::query("SELECT username, role, created_ms, cameras, totp_secret IS NOT NULL AS totp, talk FROM users ORDER BY username")
                .fetch_all(&self.pool)
                .await?;
        rows.iter()
            .map(|r| {
                Ok(UserRecord {
                    username: r.try_get("username")?,
                    role: r.try_get("role")?,
                    created_ms: r.try_get("created_ms")?,
                    cameras: cameras_from_row(r)?,
                    totp: r.try_get("totp")?,
                    talk: r.try_get::<i64, _>("talk")? != 0,
                })
            })
            .collect()
    }

    /// Password hash and role of an account.
    pub async fn user_secret(&self, username: &str) -> Result<Option<(String, String)>, DbError> {
        let row = sqlx::query("SELECT password_hash, role FROM users WHERE username = ?")
            .bind(username)
            .fetch_optional(&self.pool)
            .await?;
        row.map(|r| Ok((r.try_get("password_hash")?, r.try_get("role")?)))
            .transpose()
    }

    /// Cameras an account may see (`None`: all of them, also for an unknown
    /// account).
    pub async fn user_cameras(&self, username: &str) -> Result<Option<Vec<String>>, DbError> {
        let row = sqlx::query("SELECT cameras FROM users WHERE username = ?")
            .bind(username)
            .fetch_optional(&self.pool)
            .await?;
        row.map_or(Ok(None), |r| cameras_from_row(&r))
    }

    /// Whether an account was given the right to talk through the cameras
    /// (false for an unknown account).
    pub async fn user_talk(&self, username: &str) -> Result<bool, DbError> {
        let row = sqlx::query("SELECT talk FROM users WHERE username = ?")
            .bind(username)
            .fetch_optional(&self.pool)
            .await?;
        row.map_or(Ok(false), |r| Ok(r.try_get::<i64, _>("talk")? != 0))
    }

    /// Gives or takes the right to talk through the cameras; false if the
    /// account does not exist.
    pub async fn set_user_talk(&self, username: &str, talk: bool) -> Result<bool, DbError> {
        let done = sqlx::query("UPDATE users SET talk = ? WHERE username = ?")
            .bind(i64::from(talk))
            .bind(username)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() == 1)
    }

    /// Sets the cameras an account may see (`None`: all of them); false if
    /// the account does not exist.
    pub async fn set_user_cameras(
        &self,
        username: &str,
        cameras: Option<&[String]>,
    ) -> Result<bool, DbError> {
        let json = cameras.map(serde_json::to_string).transpose()?;
        let done = sqlx::query("UPDATE users SET cameras = ? WHERE username = ?")
            .bind(json)
            .bind(username)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() == 1)
    }

    /// Lets every account limited to some cameras that sees `source` see
    /// `copy` too (a camera made as a copy of it); how many accounts were
    /// changed. Accounts that see every camera are left alone.
    pub async fn copy_camera_access(&self, source: &str, copy: &str) -> Result<usize, DbError> {
        let mut tx = self.pool.begin().await?;
        let rows = sqlx::query("SELECT username, cameras FROM users WHERE cameras IS NOT NULL")
            .fetch_all(&mut *tx)
            .await?;
        let mut changed = 0;
        for row in &rows {
            let Some(mut cameras) = cameras_from_row(row)? else {
                continue;
            };
            if !cameras.iter().any(|c| c == source) || cameras.iter().any(|c| c == copy) {
                continue;
            }
            cameras.push(copy.to_owned());
            let username: String = row.try_get("username")?;
            sqlx::query("UPDATE users SET cameras = ? WHERE username = ?")
                .bind(serde_json::to_string(&cameras)?)
                .bind(username)
                .execute(&mut *tx)
                .await?;
            changed += 1;
        }
        tx.commit().await?;
        Ok(changed)
    }

    /// Creates an account; false if the name is taken.
    pub async fn create_user(
        &self,
        username: &str,
        password_hash: &str,
        role: &str,
        now_ms: i64,
    ) -> Result<bool, DbError> {
        let done = sqlx::query(
            "INSERT INTO users (username, password_hash, role, created_ms) VALUES (?, ?, ?, ?) \n             ON CONFLICT (username) DO NOTHING",
        )
        .bind(username)
        .bind(password_hash)
        .bind(role)
        .bind(now_ms)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    /// Changes the password and/or role of an account; false if it does not
    /// exist. A new password ends the sessions of the account and, unless
    /// told otherwise, revokes its API tokens: all of it is done, or nothing.
    pub async fn update_user(
        &self,
        username: &str,
        password: Option<NewPassword<'_>>,
        role: Option<&str>,
    ) -> Result<bool, DbError> {
        let mut tx = self.pool.begin().await?;
        let done = sqlx::query(
            "UPDATE users SET password_hash = COALESCE(?, password_hash), role = COALESCE(?, role) \
             WHERE username = ?",
        )
        .bind(password.map(|p| p.hash))
        .bind(role)
        .bind(username)
        .execute(&mut *tx)
        .await?;
        if let Some(password) = password {
            sqlx::query("DELETE FROM sessions WHERE username = ?")
                .bind(username)
                .execute(&mut *tx)
                .await?;
            if password.revoke_tokens {
                sqlx::query("DELETE FROM api_tokens WHERE username = ?")
                    .bind(username)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        tx.commit().await?;
        Ok(done.rows_affected() == 1)
    }

    /// Deletes an account, its sessions, its API tokens and its recovery
    /// codes; false if it did not exist.
    pub async fn delete_user(&self, username: &str) -> Result<bool, DbError> {
        self.delete_sessions_of(username).await?;
        sqlx::query("DELETE FROM api_tokens WHERE username = ?")
            .bind(username)
            .execute(&self.pool)
            .await?;
        sqlx::query("DELETE FROM recovery_codes WHERE username = ?")
            .bind(username)
            .execute(&self.pool)
            .await?;
        let done = sqlx::query("DELETE FROM users WHERE username = ?")
            .bind(username)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() == 1)
    }

    /// The last release whose « Quoi de neuf » the account has seen: `None`
    /// when there is no such account, `Some(None)` when it has seen none.
    pub async fn user_seen_version(
        &self,
        username: &str,
    ) -> Result<Option<Option<String>>, DbError> {
        let row = sqlx::query("SELECT last_seen_version FROM users WHERE username = ?")
            .bind(username)
            .fetch_optional(&self.pool)
            .await?;
        Ok(match row {
            Some(r) => Some(r.try_get("last_seen_version")?),
            None => None,
        })
    }

    /// Records that the account has seen the « Quoi de neuf » of `version`;
    /// false if it does not exist.
    pub async fn set_user_seen_version(
        &self,
        username: &str,
        version: &str,
    ) -> Result<bool, DbError> {
        let done = sqlx::query("UPDATE users SET last_seen_version = ? WHERE username = ?")
            .bind(version)
            .bind(username)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() == 1)
    }

    /// The TOTP secret of an account (base32), if its two-step login is on.
    pub async fn user_totp(&self, username: &str) -> Result<Option<String>, DbError> {
        Ok(
            sqlx::query("SELECT totp_secret FROM users WHERE username = ?")
                .bind(username)
                .fetch_optional(&self.pool)
                .await?
                .map(|r| r.try_get::<Option<String>, _>("totp_secret"))
                .transpose()?
                .flatten(),
        )
    }

    /// Turns the two-step login of an account on with `secret`, with these
    /// recovery codes (SHA-256), or off (`None`, codes forgotten); false if
    /// the account does not exist.
    pub async fn set_user_totp(
        &self,
        username: &str,
        secret: Option<&str>,
        recovery_hashes: &[String],
    ) -> Result<bool, DbError> {
        let mut tx = self.pool.begin().await?;
        let done =
            sqlx::query("UPDATE users SET totp_secret = ?, totp_step = NULL WHERE username = ?")
                .bind(secret)
                .bind(username)
                .execute(&mut *tx)
                .await?;
        sqlx::query("DELETE FROM recovery_codes WHERE username = ?")
            .bind(username)
            .execute(&mut *tx)
            .await?;
        if secret.is_some() {
            for hash in recovery_hashes {
                sqlx::query(
                    "INSERT OR IGNORE INTO recovery_codes (username, code_hash) VALUES (?, ?)",
                )
                .bind(username)
                .bind(hash)
                .execute(&mut *tx)
                .await?;
            }
        }
        tx.commit().await?;
        Ok(done.rows_affected() == 1)
    }

    /// Records that the code of 30-second `step` was used; false if that
    /// step, or a later one, was already used (a code works once).
    pub async fn use_totp_step(&self, username: &str, step: i64) -> Result<bool, DbError> {
        let done = sqlx::query(
            "UPDATE users SET totp_step = ? WHERE username = ?              AND totp_secret IS NOT NULL AND (totp_step IS NULL OR totp_step < ?)",
        )
        .bind(step)
        .bind(username)
        .bind(step)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    /// Uses a recovery code (SHA-256); false if it is not one of the account.
    pub async fn use_recovery_code(
        &self,
        username: &str,
        code_hash: &str,
    ) -> Result<bool, DbError> {
        let done = sqlx::query("DELETE FROM recovery_codes WHERE username = ? AND code_hash = ?")
            .bind(username)
            .bind(code_hash)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() == 1)
    }

    /// Recovery codes an account has left.
    pub async fn recovery_codes_left(&self, username: &str) -> Result<i64, DbError> {
        Ok(
            sqlx::query("SELECT COUNT(*) AS n FROM recovery_codes WHERE username = ?")
                .bind(username)
                .fetch_one(&self.pool)
                .await?
                .try_get("n")?,
        )
    }

    /// Creates an API token (SHA-256 of its secret); its identifier.
    pub async fn create_api_token(
        &self,
        username: &str,
        name: &str,
        token_hash: &str,
        read_only: bool,
        now_ms: i64,
    ) -> Result<i64, DbError> {
        Ok(sqlx::query(
            "INSERT INTO api_tokens (username, name, token_hash, read_only, created_ms)              VALUES (?, ?, ?, ?, ?)",
        )
        .bind(username)
        .bind(name)
        .bind(token_hash)
        .bind(read_only)
        .bind(now_ms)
        .execute(&self.pool)
        .await?
        .last_insert_rowid())
    }

    /// The API tokens of an account, newest first.
    pub async fn api_tokens(&self, username: &str) -> Result<Vec<ApiTokenRecord>, DbError> {
        let rows = sqlx::query(
            "SELECT id, username, name, read_only, created_ms, last_used_ms FROM api_tokens              WHERE username = ? ORDER BY id DESC",
        )
        .bind(username)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                Ok(ApiTokenRecord {
                    id: r.try_get("id")?,
                    username: r.try_get("username")?,
                    name: r.try_get("name")?,
                    read_only: r.try_get("read_only")?,
                    created_ms: r.try_get("created_ms")?,
                    last_used_ms: r.try_get("last_used_ms")?,
                })
            })
            .collect()
    }

    /// Revokes an API token of an account; false if it has no such token.
    pub async fn delete_api_token(&self, username: &str, id: i64) -> Result<bool, DbError> {
        let done = sqlx::query("DELETE FROM api_tokens WHERE id = ? AND username = ?")
            .bind(id)
            .bind(username)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() == 1)
    }

    /// Who the API token of this SHA-256 signs in as.
    pub async fn api_token_user(&self, token_hash: &str) -> Result<Option<TokenUser>, DbError> {
        let row = sqlx::query(
            "SELECT t.id, t.read_only, t.last_used_ms, u.username, u.role, u.cameras              FROM api_tokens t JOIN users u ON u.username = t.username WHERE t.token_hash = ?",
        )
        .bind(token_hash)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|r| {
            Ok(TokenUser {
                id: r.try_get("id")?,
                username: r.try_get("username")?,
                role: r.try_get("role")?,
                cameras: cameras_from_row(&r)?,
                read_only: r.try_get("read_only")?,
                last_used_ms: r.try_get("last_used_ms")?,
            })
        })
        .transpose()
    }

    /// Records the last use of an API token.
    pub async fn touch_api_token(&self, id: i64, now_ms: i64) -> Result<(), DbError> {
        sqlx::query("UPDATE api_tokens SET last_used_ms = ? WHERE id = ?")
            .bind(now_ms)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Records a login session.
    pub async fn create_session(
        &self,
        token_hash: &str,
        username: &str,
        now_ms: i64,
        expires_ms: i64,
    ) -> Result<(), DbError> {
        sqlx::query(
            "INSERT INTO sessions (token_hash, username, created_ms, expires_ms) VALUES (?, ?, ?, ?)",
        )
        .bind(token_hash)
        .bind(username)
        .bind(now_ms)
        .bind(expires_ms)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Account, role and visible cameras (`None`: all) of a valid session.
    pub async fn session_user(
        &self,
        token_hash: &str,
        now_ms: i64,
    ) -> Result<Option<(String, String, Option<Vec<String>>)>, DbError> {
        let row = sqlx::query(
            "SELECT u.username, u.role, u.cameras FROM sessions s \
             JOIN users u ON u.username = s.username \
             WHERE s.token_hash = ? AND s.expires_ms > ?",
        )
        .bind(token_hash)
        .bind(now_ms)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|r| {
            Ok((
                r.try_get("username")?,
                r.try_get("role")?,
                cameras_from_row(&r)?,
            ))
        })
        .transpose()
    }

    /// Ends a session.
    pub async fn delete_session(&self, token_hash: &str) -> Result<(), DbError> {
        sqlx::query("DELETE FROM sessions WHERE token_hash = ?")
            .bind(token_hash)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Ends every session of an account (password changed, account removed).
    pub async fn delete_sessions_of(&self, username: &str) -> Result<(), DbError> {
        sqlx::query("DELETE FROM sessions WHERE username = ?")
            .bind(username)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Forgets expired sessions.
    pub async fn purge_sessions(&self, now_ms: i64) -> Result<u64, DbError> {
        Ok(sqlx::query("DELETE FROM sessions WHERE expires_ms <= ?")
            .bind(now_ms)
            .execute(&self.pool)
            .await?
            .rows_affected())
    }

    /// Adds a line to the activity log of the accounts.
    pub async fn add_audit(
        &self,
        at_ms: i64,
        username: Option<&str>,
        client: &str,
        action: &str,
        status: u16,
    ) -> Result<(), DbError> {
        sqlx::query(
            "INSERT INTO audit (at_ms, username, client, action, status) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(at_ms)
        .bind(username)
        .bind(client)
        .bind(action)
        .bind(i64::from(status))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// The activity log, newest first: at most `limit` lines, older than the
    /// line `before` when given (to read the next page), whose action starts
    /// with `prefix` when given (`mcp:`).
    pub async fn audit(
        &self,
        before: Option<i64>,
        limit: u32,
        prefix: Option<&str>,
    ) -> Result<Vec<AuditEntry>, DbError> {
        let rows = sqlx::query(
            "SELECT id, at_ms, username, client, action, status FROM audit \
             WHERE (?1 IS NULL OR id < ?1) \
             AND (?3 IS NULL OR substr(action, 1, length(?3)) = ?3) \
             ORDER BY id DESC LIMIT ?2",
        )
        .bind(before)
        .bind(i64::from(limit))
        .bind(prefix)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                let status: i64 = r.try_get("status")?;
                Ok(AuditEntry {
                    id: r.try_get("id")?,
                    at_ms: r.try_get("at_ms")?,
                    username: r.try_get("username")?,
                    client: r.try_get("client")?,
                    action: r.try_get("action")?,
                    status: u16::try_from(status).unwrap_or(0),
                })
            })
            .collect()
    }

    /// Forgets the lines of the activity log older than `before_ms`, and the
    /// oldest ones beyond the `keep` most recent; returns how many went.
    pub async fn purge_audit(&self, before_ms: i64, keep: u32) -> Result<u64, DbError> {
        Ok(sqlx::query(
            "DELETE FROM audit WHERE at_ms < ?1 \
             OR id <= (SELECT id FROM audit ORDER BY id DESC LIMIT 1 OFFSET ?2)",
        )
        .bind(before_ms)
        .bind(i64::from(keep))
        .execute(&self.pool)
        .await?
        .rows_affected())
    }

    /// Camera, start and recognized object labels of every event started in
    /// `[from_ms, to_ms)`, for statistics (no thumbnails nor zones).
    pub async fn event_summaries(
        &self,
        from_ms: i64,
        to_ms: i64,
    ) -> Result<Vec<(String, i64, Vec<String>)>, DbError> {
        let rows = sqlx::query(
            "SELECT camera, start_ms, objects FROM events WHERE start_ms >= ? AND start_ms < ?",
        )
        .bind(from_ms)
        .bind(to_ms)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                let objects: String = r.try_get("objects")?;
                let mut labels: Vec<String> = serde_json::from_str::<Vec<DetectedObject>>(&objects)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|o| o.counts())
                    .map(|o| o.label)
                    .collect();
                labels.sort_unstable();
                labels.dedup();
                Ok((r.try_get("camera")?, r.try_get("start_ms")?, labels))
            })
            .collect()
    }

    /// Records a crossing of line `line` of `camera`.
    pub async fn add_crossing(
        &self,
        camera: &str,
        line: &str,
        forward: bool,
        at_ms: i64,
    ) -> Result<(), DbError> {
        sqlx::query("INSERT INTO crossings (camera, line, forward, at_ms) VALUES (?, ?, ?, ?)")
            .bind(camera)
            .bind(line)
            .bind(forward)
            .bind(at_ms)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Crossings in `[from_ms, to_ms)`: camera, line, forward, time.
    pub async fn crossings(
        &self,
        from_ms: i64,
        to_ms: i64,
    ) -> Result<Vec<(String, String, bool, i64)>, DbError> {
        sqlx::query(
            "SELECT camera, line, forward, at_ms FROM crossings WHERE at_ms >= ? AND at_ms < ? ORDER BY at_ms",
        )
        .bind(from_ms)
        .bind(to_ms)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(|r| {
            Ok((
                r.try_get("camera")?,
                r.try_get("line")?,
                r.try_get("forward")?,
                r.try_get("at_ms")?,
            ))
        })
        .collect()
    }

    /// Directions of the crossings of one line since `from_ms`, in order
    /// (`true`: in the arrow direction).
    pub async fn line_crossings_since(
        &self,
        camera: &str,
        line: &str,
        from_ms: i64,
    ) -> Result<Vec<bool>, DbError> {
        sqlx::query(
            "SELECT forward FROM crossings WHERE camera = ? AND line = ? AND at_ms >= ? ORDER BY at_ms, id",
        )
        .bind(camera)
        .bind(line)
        .bind(from_ms)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(|r| Ok(r.try_get("forward")?))
        .collect()
    }

    /// Last manual reset of the presence count of a line, if any.
    pub async fn presence_reset(&self, camera: &str, line: &str) -> Result<Option<i64>, DbError> {
        Ok(
            sqlx::query("SELECT at_ms FROM presence_resets WHERE camera = ? AND line = ?")
                .bind(camera)
                .bind(line)
                .fetch_optional(&self.pool)
                .await?
                .map(|r| r.try_get("at_ms"))
                .transpose()?,
        )
    }

    /// Records a manual reset of the presence count of a line.
    pub async fn set_presence_reset(
        &self,
        camera: &str,
        line: &str,
        at_ms: i64,
    ) -> Result<(), DbError> {
        sqlx::query(
            "INSERT INTO presence_resets (camera, line, at_ms) VALUES (?, ?, ?) \
             ON CONFLICT (camera, line) DO UPDATE SET at_ms = excluded.at_ms",
        )
        .bind(camera)
        .bind(line)
        .bind(at_ms)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Adds a bookmark.
    pub async fn add_bookmark(
        &self,
        camera: &str,
        at_ms: i64,
        note: &str,
        author: Option<&str>,
        now_ms: i64,
    ) -> Result<Bookmark, DbError> {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO bookmarks (camera, at_ms, note, author, created_ms) \
             VALUES (?, ?, ?, ?, ?) RETURNING id",
        )
        .bind(camera)
        .bind(at_ms)
        .bind(note)
        .bind(author)
        .bind(now_ms)
        .fetch_one(&self.pool)
        .await?;
        Ok(Bookmark {
            id,
            camera: camera.to_owned(),
            at_ms,
            note: note.to_owned(),
            author: author.map(str::to_owned),
            created_ms: now_ms,
        })
    }

    /// Bookmarks from `from_ms` (included) to `to_ms` (excluded), of one
    /// camera or all, oldest first, `limit` at most.
    pub async fn bookmarks(
        &self,
        from_ms: i64,
        to_ms: i64,
        camera: Option<&str>,
        limit: u32,
    ) -> Result<Vec<Bookmark>, DbError> {
        let rows = sqlx::query(
            "SELECT id, camera, at_ms, note, author, created_ms FROM bookmarks \
             WHERE at_ms >= ? AND at_ms < ? AND (? IS NULL OR camera = ?) \
             ORDER BY at_ms LIMIT ?",
        )
        .bind(from_ms)
        .bind(to_ms)
        .bind(camera)
        .bind(camera)
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| Bookmark::from_row(r).map_err(DbError::from))
            .collect()
    }

    /// One bookmark.
    pub async fn bookmark(&self, id: i64) -> Result<Option<Bookmark>, DbError> {
        sqlx::query(
            "SELECT id, camera, at_ms, note, author, created_ms FROM bookmarks WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .map(|r| Bookmark::from_row(&r).map_err(DbError::from))
        .transpose()
    }

    /// Removes a bookmark; `false` if there was none with this identifier.
    pub async fn delete_bookmark(&self, id: i64) -> Result<bool, DbError> {
        Ok(sqlx::query("DELETE FROM bookmarks WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?
            .rows_affected()
            > 0)
    }

    /// Order of the cameras chosen in the interface (identifiers, first
    /// first); empty: the order of the configuration.
    pub async fn camera_order(&self) -> Result<Vec<String>, DbError> {
        sqlx::query("SELECT camera FROM camera_order ORDER BY position")
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(|r| r.try_get("camera").map_err(DbError::from))
            .collect()
    }

    /// Replaces the order of the cameras (empty: back to the configuration).
    pub async fn set_camera_order(&self, cameras: &[String]) -> Result<(), DbError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM camera_order")
            .execute(&mut *tx)
            .await?;
        for (position, camera) in cameras.iter().enumerate() {
            sqlx::query("INSERT INTO camera_order (camera, position) VALUES (?, ?)")
                .bind(camera)
                .bind(i64::try_from(position).unwrap_or(i64::MAX))
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Cameras left out of the overview.
    pub async fn overview_hidden(&self) -> Result<Vec<String>, DbError> {
        sqlx::query("SELECT camera FROM overview_hidden ORDER BY camera")
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(|r| r.try_get("camera").map_err(DbError::from))
            .collect()
    }

    /// Replaces the cameras left out of the overview.
    pub async fn set_overview_hidden(&self, cameras: &[String]) -> Result<(), DbError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM overview_hidden")
            .execute(&mut *tx)
            .await?;
        for camera in cameras {
            sqlx::query("INSERT OR IGNORE INTO overview_hidden (camera) VALUES (?)")
                .bind(camera)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Settings of the video wall (JSON, as the API writes them), if chosen.
    pub async fn wall_settings(&self) -> Result<Option<String>, DbError> {
        Ok(
            sqlx::query("SELECT settings FROM wall_settings WHERE id = 1")
                .fetch_optional(&self.pool)
                .await?
                .map(|r| r.try_get("settings"))
                .transpose()?,
        )
    }

    /// Stores the settings of the video wall (JSON).
    pub async fn set_wall_settings(&self, json: &str) -> Result<(), DbError> {
        sqlx::query(
            "INSERT INTO wall_settings (id, settings) VALUES (1, ?) \
             ON CONFLICT(id) DO UPDATE SET settings = excluded.settings",
        )
        .bind(json)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// The arrows between cameras (JSON of `JourneySettings`), if chosen.
    pub async fn journey_settings(&self) -> Result<Option<String>, DbError> {
        Ok(
            sqlx::query("SELECT settings FROM journey_settings WHERE id = 1")
                .fetch_optional(&self.pool)
                .await?
                .map(|r| r.try_get("settings"))
                .transpose()?,
        )
    }

    /// Stores the arrows between cameras (JSON).
    pub async fn set_journey_settings(&self, json: &str) -> Result<(), DbError> {
        sqlx::query(
            "INSERT INTO journey_settings (id, settings) VALUES (1, ?) \
             ON CONFLICT(id) DO UPDATE SET settings = excluded.settings",
        )
        .bind(json)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Puts the events `ids` into the journey `journey` (the identifier of
    /// its first event).
    pub async fn set_journey(&self, ids: &[i64], journey: i64) -> Result<(), DbError> {
        sqlx::query("UPDATE events SET journey = ?1 WHERE id IN (SELECT value FROM json_each(?2))")
            .bind(journey)
            .bind(serde_json::to_string(ids)?)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// The events of a journey, in order; empty when there is none (or its
    /// events were removed by the retention).
    pub async fn journey_events(&self, journey: i64) -> Result<Vec<DetectionEvent>, DbError> {
        let rows = sqlx::query("SELECT * FROM events WHERE journey = ? ORDER BY start_ms, id")
            .bind(journey)
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(event_from_row).collect()
    }

    // --- Face recognition (issue #47) ---

    /// Creates a person with `name` and returns them (no faces yet).
    pub async fn create_person(&self, name: &str, now_ms: i64) -> Result<FacePerson, DbError> {
        let id: i64 = sqlx::query_scalar(
            // Never the identifier of someone removed: their sensors may
            // still be on the MQTT broker.
            "INSERT INTO face_people (id, name, created_ms) \
             SELECT MAX((SELECT COALESCE(MAX(id), 0) FROM face_people), \
                        (SELECT COALESCE(MAX(id), 0) FROM face_people_gone)) + 1, ?, ? \
             RETURNING id",
        )
        .bind(name)
        .bind(now_ms)
        .fetch_one(&self.pool)
        .await?;
        Ok(FacePerson {
            id,
            name: name.to_owned(),
            created_ms: now_ms,
            faces: 0,
            thumbnail_face: None,
        })
    }

    /// Renames a person, on their past events too (found and erased by
    /// name); false if no such person.
    pub async fn rename_person(&self, id: i64, name: &str) -> Result<bool, DbError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query(EVENTS_OF_PERSON_SET)
            .bind(id)
            .bind(name)
            .bind(false)
            .execute(&mut *tx)
            .await?;
        let renamed = sqlx::query("UPDATE face_people SET name = ? WHERE id = ?")
            .bind(name)
            .bind(id)
            .execute(&mut *tx)
            .await?
            .rows_affected()
            > 0;
        tx.commit().await?;
        Ok(renamed)
    }

    /// Deletes a person and every face of theirs; with `forget_events`, their
    /// name is erased from the past events too (unless someone else enrolled
    /// has the same). Returns how many events lost it. The thumbnails are
    /// left to delete: see [`Self::thumbnails_to_delete`].
    pub async fn delete_person(&self, id: i64, forget_events: bool) -> Result<u64, DbError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT OR IGNORE INTO face_thumbnails_to_delete (thumbnail) \
             SELECT thumbnail FROM face_embeddings WHERE person = ? AND thumbnail <> ''",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT OR IGNORE INTO face_people_gone (id) SELECT id FROM face_people WHERE id = ?",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
        let mut cleared = 0;
        if forget_events {
            cleared = sqlx::query(EVENTS_OF_PERSON_SET)
                .bind(id)
                .bind(None::<&str>)
                .bind(true)
                .execute(&mut *tx)
                .await?
                .rows_affected();
        }
        sqlx::query("DELETE FROM face_people WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(cleared)
    }

    /// Thumbnails of removed faces whose file is still to delete.
    pub async fn thumbnails_to_delete(&self) -> Result<Vec<String>, DbError> {
        Ok(
            sqlx::query_scalar("SELECT thumbnail FROM face_thumbnails_to_delete")
                .fetch_all(&self.pool)
                .await?,
        )
    }

    /// The file of this thumbnail is gone.
    pub async fn thumbnail_deleted(&self, thumbnail: &str) -> Result<(), DbError> {
        sqlx::query("DELETE FROM face_thumbnails_to_delete WHERE thumbnail = ?")
            .bind(thumbnail)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Identifiers of everyone ever enrolled, removed or not.
    pub async fn known_people(&self) -> Result<Vec<i64>, DbError> {
        Ok(
            sqlx::query_scalar("SELECT id FROM face_people UNION SELECT id FROM face_people_gone")
                .fetch_all(&self.pool)
                .await?,
        )
    }

    /// Every person, with their face count and the id of one of their faces to
    /// show them (their most recent one), newest first. The face id must come
    /// from the person's own rows — a plain `MIN`/`MAX` over joined columns is
    /// not guaranteed to pick the same row — so it is a correlated subquery.
    pub async fn people(&self) -> Result<Vec<FacePerson>, DbError> {
        let rows = sqlx::query(
            "SELECT p.id, p.name, p.created_ms, COUNT(e.id) AS faces, \
                    (SELECT f.id FROM face_embeddings f WHERE f.person = p.id \
                     ORDER BY f.at_ms DESC, f.id DESC LIMIT 1) AS thumbnail_face \
             FROM face_people p LEFT JOIN face_embeddings e ON e.person = p.id \
             GROUP BY p.id ORDER BY p.created_ms DESC, p.id DESC",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                Ok(FacePerson {
                    id: r.try_get("id")?,
                    name: r.try_get("name")?,
                    created_ms: r.try_get("created_ms")?,
                    faces: r.try_get("faces")?,
                    thumbnail_face: r.try_get("thumbnail_face")?,
                })
            })
            .collect()
    }

    /// Adds a reference face to `person`; false if no such person.
    #[allow(clippy::too_many_arguments)]
    pub async fn add_face(
        &self,
        person: i64,
        embedding: &[f32],
        thumbnail: &str,
        camera: &str,
        day: &str,
        file: &str,
        at_ms: i64,
        now_ms: i64,
    ) -> Result<Option<i64>, DbError> {
        let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM face_people WHERE id = ?")
            .bind(person)
            .fetch_optional(&self.pool)
            .await?;
        if exists.is_none() {
            return Ok(None);
        }
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO face_embeddings \
                (person, embedding, thumbnail, camera, day, file, at_ms, created_ms) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
        )
        .bind(person)
        .bind(embedding_to_blob(embedding))
        .bind(thumbnail)
        .bind(camera)
        .bind(day)
        .bind(file)
        .bind(at_ms)
        .bind(now_ms)
        .fetch_one(&self.pool)
        .await?;
        Ok(Some(id))
    }

    /// Removes one reference face; its thumbnail is left to delete (see
    /// [`Self::thumbnails_to_delete`]).
    pub async fn delete_face(&self, id: i64) -> Result<(), DbError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT OR IGNORE INTO face_thumbnails_to_delete (thumbnail) \
             SELECT thumbnail FROM face_embeddings WHERE id = ? AND thumbnail <> ''",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM face_embeddings WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// The reference faces of `person`, newest first.
    pub async fn person_faces(&self, person: i64) -> Result<Vec<FaceEmbedding>, DbError> {
        let rows = sqlx::query(
            "SELECT * FROM face_embeddings WHERE person = ? ORDER BY created_ms DESC, id DESC",
        )
        .bind(person)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(face_embedding_from_row).collect()
    }

    /// Every reference face of every person, to compare a new face against
    /// them (live recognition). Ordered by person.
    pub async fn all_faces(&self) -> Result<Vec<FaceEmbedding>, DbError> {
        let rows = sqlx::query("SELECT * FROM face_embeddings ORDER BY person, id")
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(face_embedding_from_row).collect()
    }

    /// Removes crossings older than `before_ms` (with the events retention).
    pub async fn delete_crossings_before(&self, before_ms: i64) -> Result<u64, DbError> {
        Ok(sqlx::query("DELETE FROM crossings WHERE at_ms < ?")
            .bind(before_ms)
            .execute(&self.pool)
            .await?
            .rows_affected())
    }

    /// Protects the recordings of `camera` between `start_ms` and `end_ms`.
    pub async fn protect(
        &self,
        camera: &str,
        start_ms: i64,
        end_ms: i64,
        note: &str,
        now_ms: i64,
    ) -> Result<ProtectedRange, DbError> {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO protected_ranges (camera, start_ms, end_ms, note, created_ms) \
             VALUES (?, ?, ?, ?, ?) RETURNING id",
        )
        .bind(camera)
        .bind(start_ms)
        .bind(end_ms)
        .bind(note)
        .bind(now_ms)
        .fetch_one(&self.pool)
        .await?;
        Ok(ProtectedRange {
            id,
            camera: camera.to_owned(),
            start_ms,
            end_ms,
            note: note.to_owned(),
            created_ms: now_ms,
        })
    }

    /// Removes a protection; `false` if there was none with this identifier.
    pub async fn unprotect(&self, id: i64) -> Result<bool, DbError> {
        Ok(sqlx::query("DELETE FROM protected_ranges WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?
            .rows_affected()
            > 0)
    }

    /// Every protected period, most recent first.
    pub async fn protected_ranges(&self) -> Result<Vec<ProtectedRange>, DbError> {
        sqlx::query("SELECT * FROM protected_ranges ORDER BY start_ms DESC")
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(protected_from_row)
            .collect()
    }

    /// Adds or replaces a segment in the index.
    pub async fn upsert_segment(&self, s: &SegmentRecord) -> Result<(), DbError> {
        sqlx::query(
            "INSERT INTO segments (destination, camera, day, file, start_ms, end_ms, bytes) \n             VALUES (?, ?, ?, ?, ?, ?, ?) \n             ON CONFLICT (destination, camera, file) DO UPDATE SET \n             day = excluded.day, start_ms = excluded.start_ms, end_ms = excluded.end_ms, \n             bytes = excluded.bytes",
        )
        .bind(&s.destination)
        .bind(&s.camera)
        .bind(&s.day)
        .bind(&s.file)
        .bind(s.start_ms)
        .bind(s.end_ms)
        .bind(i64::try_from(s.bytes).unwrap_or(i64::MAX))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Segments of a camera overlapping `[from_ms, to_ms)`, by start then destination.
    pub async fn segments(
        &self,
        camera: &str,
        from_ms: i64,
        to_ms: i64,
    ) -> Result<Vec<SegmentRecord>, DbError> {
        let rows = sqlx::query(
            "SELECT * FROM segments WHERE camera = ? AND start_ms < ? AND end_ms > ? \n             ORDER BY start_ms, destination",
        )
        .bind(camera)
        .bind(to_ms)
        .bind(from_ms)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(segment_from_row).collect()
    }

    /// Every indexed segment of a destination (for reconciliation with the files).
    pub async fn destination_segments(
        &self,
        destination: &str,
    ) -> Result<Vec<SegmentRecord>, DbError> {
        let rows = sqlx::query("SELECT * FROM segments WHERE destination = ?")
            .bind(destination)
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(segment_from_row).collect()
    }

    /// The index summed per destination, camera and day (storage figures
    /// without walking the files).
    pub async fn segment_totals(&self) -> Result<Vec<SegmentTotal>, DbError> {
        let rows = sqlx::query(
            "SELECT destination, camera, day, COUNT(*) AS n, SUM(bytes) AS bytes,              MIN(start_ms) AS oldest, MAX(start_ms) AS newest              FROM segments GROUP BY destination, camera, day",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                let n: i64 = r.try_get("n")?;
                let bytes: i64 = r.try_get("bytes")?;
                Ok(SegmentTotal {
                    destination: r.try_get("destination")?,
                    camera: r.try_get("camera")?,
                    day: r.try_get("day")?,
                    segments: u64::try_from(n).unwrap_or(0),
                    bytes: u64::try_from(bytes).unwrap_or(0),
                    oldest_ms: r.try_get("oldest")?,
                    newest_ms: r.try_get("newest")?,
                })
            })
            .collect()
    }

    /// Removes a segment from the index.
    pub async fn delete_segment(
        &self,
        destination: &str,
        camera: &str,
        file: &str,
    ) -> Result<(), DbError> {
        sqlx::query("DELETE FROM segments WHERE destination = ? AND camera = ? AND file = ?")
            .bind(destination)
            .bind(camera)
            .bind(file)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Forgets the segments of destinations that no longer exist.
    pub async fn retain_destinations(&self, ids: &[String]) -> Result<u64, DbError> {
        let all: Vec<String> = sqlx::query_scalar("SELECT DISTINCT destination FROM segments")
            .fetch_all(&self.pool)
            .await?;
        let mut removed = 0;
        for d in all.into_iter().filter(|d| !ids.contains(d)) {
            removed += sqlx::query("DELETE FROM segments WHERE destination = ?")
                .bind(d)
                .execute(&self.pool)
                .await?
                .rows_affected();
        }
        Ok(removed)
    }

    /// Stores the resource use of one minute (a row per scope; a minute
    /// stored again replaces the earlier one).
    pub async fn insert_usage(&self, rows: &[UsageMinute]) -> Result<(), DbError> {
        const SQL: &str = "INSERT OR REPLACE INTO usage_minutes (minute_ms, scope,              cpu_mean, cpu_peak, mem_mean, mem_peak, kbps_mean, kbps_peak, gpu_mean, gpu_peak,              host_cpu_mean, host_cpu_peak, host_mem_mean, host_mem_peak, net_rx_mean, net_rx_peak,              net_tx_mean, net_tx_peak, ai_count, ai_ms)              VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)";
        let mut tx = self.pool.begin().await?;
        for row in rows {
            let mut q = sqlx::query(SQL).bind(row.minute_ms).bind(&row.scope);
            for m in row.measures() {
                q = q.bind(m.map(|m| m.mean)).bind(m.map(|m| m.peak));
            }
            q.bind(i64::from(row.ai_count))
                .bind(row.ai_ms)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// The minutes of resource use from `from_ms` on, oldest first.
    pub async fn usage_since(&self, from_ms: i64) -> Result<Vec<UsageMinute>, DbError> {
        let rows = sqlx::query(
            "SELECT * FROM usage_minutes WHERE minute_ms >= ? ORDER BY minute_ms, scope",
        )
        .bind(from_ms)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(usage_from_row).collect()
    }

    /// Forgets the resource use of the minutes before `before_ms`.
    pub async fn delete_usage_before(&self, before_ms: i64) -> Result<u64, DbError> {
        Ok(sqlx::query("DELETE FROM usage_minutes WHERE minute_ms < ?")
            .bind(before_ms)
            .execute(&self.pool)
            .await?
            .rows_affected())
    }

    /// Records that backup `job` sent `path` (`bytes`: size of the local
    /// file; `start_ms`: start of a segment).
    pub async fn backup_mark_sent(
        &self,
        job: &str,
        path: &str,
        bytes: u64,
        start_ms: Option<i64>,
        sent_ms: i64,
    ) -> Result<(), DbError> {
        sqlx::query(
            "INSERT INTO backup_files (job, path, bytes, start_ms, sent_ms) VALUES (?, ?, ?, ?, ?) \
             ON CONFLICT (job, path) DO UPDATE SET bytes = excluded.bytes, \
             start_ms = excluded.start_ms, sent_ms = excluded.sent_ms",
        )
        .bind(job)
        .bind(path)
        .bind(i64::try_from(bytes).unwrap_or(i64::MAX))
        .bind(start_ms)
        .bind(sent_ms)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// What backup `job` sent under `prefix`: path → size of the local file.
    pub async fn backup_sent_under(
        &self,
        job: &str,
        prefix: &str,
    ) -> Result<HashMap<String, u64>, DbError> {
        let rows: Vec<(String, i64)> = sqlx::query_as(
            "SELECT path, bytes FROM backup_files WHERE job = ? AND path >= ?2 AND path < ?2 || char(1114111)",
        )
        .bind(job)
        .bind(prefix)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(p, b)| (p, u64::try_from(b).unwrap_or(0)))
            .collect())
    }

    /// Segments sent by `job` under `prefix` that started before
    /// `before_ms`, oldest first.
    pub async fn backup_sent_before(
        &self,
        job: &str,
        prefix: &str,
        before_ms: i64,
    ) -> Result<Vec<String>, DbError> {
        Ok(sqlx::query_scalar(
            "SELECT path FROM backup_files WHERE job = ?1 AND path >= ?2 AND path < ?2 || char(1114111) \
             AND start_ms IS NOT NULL AND start_ms < ?3 ORDER BY start_ms, path",
        )
        .bind(job)
        .bind(prefix)
        .bind(before_ms)
        .fetch_all(&self.pool)
        .await?)
    }

    /// The `limit` oldest files sent by `job` under `prefix`, with their size.
    pub async fn backup_sent_oldest(
        &self,
        job: &str,
        prefix: &str,
        limit: u32,
    ) -> Result<Vec<(String, u64)>, DbError> {
        let rows: Vec<(String, i64)> = sqlx::query_as(
            "SELECT path, bytes FROM backup_files WHERE job = ?1 AND path >= ?2 AND path < ?2 || char(1114111) \
             ORDER BY start_ms IS NULL, start_ms, sent_ms, path LIMIT ?3",
        )
        .bind(job)
        .bind(prefix)
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(p, b)| (p, u64::try_from(b).unwrap_or(0)))
            .collect())
    }

    /// Size of the local file `job` sent as `path`, if it did.
    pub async fn backup_sent_size(&self, job: &str, path: &str) -> Result<Option<u64>, DbError> {
        let bytes: Option<i64> =
            sqlx::query_scalar("SELECT bytes FROM backup_files WHERE job = ? AND path = ?")
                .bind(job)
                .bind(path)
                .fetch_optional(&self.pool)
                .await?;
        Ok(bytes.map(|b| u64::try_from(b).unwrap_or(0)))
    }

    /// Deletions `job` still has to make under `prefix`.
    pub async fn backup_pending_count(&self, job: &str, prefix: &str) -> Result<u64, DbError> {
        let n: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM backup_pending_deletes WHERE job = ?1 \
             AND path >= ?2 AND path < ?2 || char(1114111)",
        )
        .bind(job)
        .bind(prefix)
        .fetch_one(&self.pool)
        .await?;
        Ok(u64::try_from(n).unwrap_or(0))
    }

    /// Deletions `job` has to make of the files it sent as one of `bases`
    /// with any suffix of an encoding (`""`, `.zst`, `.rnvr`,
    /// `.zst.rnvr`): one statement per file.
    pub async fn backup_add_deletes_any_suffix(
        &self,
        job: &str,
        bases: &[String],
        since_ms: i64,
    ) -> Result<(), DbError> {
        let mut tx = self.pool.begin().await?;
        for base in bases {
            sqlx::query(
                "INSERT OR IGNORE INTO backup_pending_deletes (job, path, since_ms) \
                 SELECT job, path, ?3 FROM backup_files WHERE job = ?1 \
                 AND path IN (?2, ?2 || '.zst', ?2 || '.rnvr', ?2 || '.zst.rnvr')",
            )
            .bind(job)
            .bind(base)
            .bind(since_ms)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Files sent by `job` under `prefix` since `since_ms`.
    pub async fn backup_sent_since(
        &self,
        job: &str,
        prefix: &str,
        since_ms: i64,
    ) -> Result<u64, DbError> {
        let n: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM backup_files WHERE job = ?1 \
             AND path >= ?2 AND path < ?2 || char(1114111) AND sent_ms >= ?3",
        )
        .bind(job)
        .bind(prefix)
        .bind(since_ms)
        .fetch_one(&self.pool)
        .await?;
        Ok(u64::try_from(n).unwrap_or(0))
    }

    /// Files and bytes sent by `job` under `prefix`.
    pub async fn backup_totals(&self, job: &str, prefix: &str) -> Result<(u64, u64), DbError> {
        let (n, bytes): (i64, Option<i64>) = sqlx::query_as(
            "SELECT count(*), sum(bytes) FROM backup_files WHERE job = ?1 \
             AND path >= ?2 AND path < ?2 || char(1114111)",
        )
        .bind(job)
        .bind(prefix)
        .fetch_one(&self.pool)
        .await?;
        Ok((
            u64::try_from(n).unwrap_or(0),
            u64::try_from(bytes.unwrap_or(0)).unwrap_or(0),
        ))
    }

    /// Deletions `job` has to make on its destination: only the paths it
    /// sent.
    pub async fn backup_add_deletes(
        &self,
        job: &str,
        paths: &[String],
        since_ms: i64,
    ) -> Result<(), DbError> {
        let mut tx = self.pool.begin().await?;
        for path in paths {
            sqlx::query(
                "INSERT OR IGNORE INTO backup_pending_deletes (job, path, since_ms) \
                 SELECT job, path, ?3 FROM backup_files WHERE job = ?1 AND path = ?2",
            )
            .bind(job)
            .bind(path)
            .bind(since_ms)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Up to `limit` deletions `job` still has to make, oldest first.
    pub async fn backup_pending_deletes(
        &self,
        job: &str,
        limit: u32,
    ) -> Result<Vec<String>, DbError> {
        Ok(sqlx::query_scalar(
            "SELECT path FROM backup_pending_deletes WHERE job = ? ORDER BY since_ms, path LIMIT ?",
        )
        .bind(job)
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await?)
    }

    /// `path` was deleted from the destination of `job`.
    pub async fn backup_deleted(&self, job: &str, path: &str) -> Result<(), DbError> {
        let mut tx = self.pool.begin().await?;
        for sql in [
            "DELETE FROM backup_files WHERE job = ? AND path = ?",
            "DELETE FROM backup_pending_deletes WHERE job = ? AND path = ?",
        ] {
            sqlx::query(sql)
                .bind(job)
                .bind(path)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Up to `n` files sent by `job` under `prefix`, drawn at random, with
    /// their size.
    pub async fn backup_sample(
        &self,
        job: &str,
        prefix: &str,
        n: u32,
    ) -> Result<Vec<(String, u64)>, DbError> {
        let rows: Vec<(String, i64)> = sqlx::query_as(
            "SELECT path, bytes FROM backup_files WHERE job = ?1 AND path >= ?2 AND path < ?2 || char(1114111) \
             ORDER BY random() LIMIT ?3",
        )
        .bind(job)
        .bind(prefix)
        .bind(n)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(p, b)| (p, u64::try_from(b).unwrap_or(0)))
            .collect())
    }

    /// After a restored database replaced the previous one: the sessions
    /// and what the backup jobs knew they sent are forgotten (the first full
    /// pass lists the targets again).
    pub async fn forget_after_restore(&self) -> Result<(), DbError> {
        let mut tx = self.pool.begin().await?;
        for sql in [
            "DELETE FROM sessions",
            "DELETE FROM backup_files",
            "DELETE FROM backup_pending_deletes",
        ] {
            sqlx::query(sql).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Whether the database file `path` is sound (`PRAGMA integrity_check`).
    /// Opening it may write next to it (`-wal`, `-shm`): give a copy.
    pub async fn check_file(path: &Path) -> Result<(), DbError> {
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(false);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await?;
        let answer: String = sqlx::query_scalar("PRAGMA integrity_check")
            .fetch_one(&pool)
            .await?;
        pool.close().await;
        if answer == "ok" {
            Ok(())
        } else {
            Err(DbError::Io(std::io::Error::other(format!(
                "base abîmée : {answer}"
            ))))
        }
    }

    /// Forgets what `job` sent (the job was removed; its files stay on the
    /// destination).
    pub async fn backup_forget_job(&self, job: &str) -> Result<(), DbError> {
        let mut tx = self.pool.begin().await?;
        for sql in [
            "DELETE FROM backup_files WHERE job = ?",
            "DELETE FROM backup_pending_deletes WHERE job = ?",
        ] {
            sqlx::query(sql).bind(job).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// A consistent copy of the database in the new file `path`
    /// (`VACUUM INTO`); refuses an existing file.
    pub async fn snapshot_to(&self, path: &Path) -> Result<(), DbError> {
        if path.exists() {
            return Err(DbError::Io(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!("{} exists", path.display()),
            )));
        }
        let target = path
            .to_str()
            .ok_or_else(|| DbError::Io(std::io::Error::other("path is not UTF-8")))?;
        sqlx::query("VACUUM INTO ?")
            .bind(target)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Closes the connections (pending writes are flushed).
    pub async fn close(&self) {
        self.pool.close().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustnvr_core::MotionZone;

    #[tokio::test]
    async fn received_events_replace_a_day_and_keep_their_pictures() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        let here = CameraId::new("maison__jardin").expect("id");
        let local = CameraId::new("jardin").expect("id");
        // A local event with the same identifier as the sender's.
        let mine = db
            .start_event(&local, EventKind::Motion, 10_000, 0.1, &[])
            .await
            .expect("start");
        let received = |id: i64, start: i64| DetectionEvent {
            id,
            camera: local.clone(),
            kind: EventKind::Motion,
            start_ms: start,
            end_ms: Some(start + 5_000),
            score: 0.4,
            zones: vec!["Allée".into()],
            has_thumbnail: true,
            objects: Vec::new(),
            journey: Some(id),
            description: None,
            person: None,
            person_score: None,
        };
        let picture = dir
            .path()
            .join("received/maison/images/thumbnails/jardin/1.jpg");
        std::fs::create_dir_all(picture.parent().expect("dir")).expect("mkdir");
        std::fs::write(&picture, b"jpeg").expect("write");
        let day = 86_400_000;
        let n = db
            .replace_received_events(
                &here,
                0,
                day,
                &[
                    (received(mine.id, 20_000), Some(picture.clone())),
                    (received(2, 30_000), None),
                    // Another day: left out.
                    (received(3, day + 1), None),
                ],
            )
            .await
            .expect("replace");
        assert_eq!(n, 2);
        let filter = |camera: &CameraId| EventFilter {
            camera: Some(camera.clone()),
            from_ms: 0,
            to_ms: 2 * day,
            limit: 100,
            ..Default::default()
        };
        let got = db.events(&filter(&here)).await.expect("events");
        assert_eq!(got.len(), 2);
        assert!(got.iter().all(|e| e.camera == here && e.journey.is_none()));
        let with_picture = got.iter().find(|e| e.start_ms == 20_000).expect("event");
        assert_eq!(
            db.thumbnail_path(with_picture.id).await.expect("path"),
            Some(picture.clone())
        );
        // The local event is untouched.
        assert_eq!(db.events(&filter(&local)).await.expect("events").len(), 1);
        // The same day again: replaced, not added.
        db.replace_received_events(&here, 0, day, &[(received(9, 40_000), None)])
            .await
            .expect("replace");
        let got = db.events(&filter(&here)).await.expect("events");
        assert_eq!(got.iter().map(|e| e.start_ms).collect::<Vec<_>>(), [40_000]);
        // The retention of the events never deletes a received picture.
        db.replace_received_events(
            &here,
            0,
            day,
            &[(received(1, 20_000), Some(picture.clone()))],
        )
        .await
        .expect("replace");
        db.delete_events_before(i64::MAX).await.expect("purge");
        assert!(picture.is_file());
    }

    #[tokio::test]
    async fn backup_ledger() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        db.backup_mark_sent("nas", "videos/a/1.mp4", 10, Some(1_000), 5)
            .await
            .expect("mark");
        db.backup_mark_sent("nas", "videos/a/2.mp4", 20, Some(2_000), 6)
            .await
            .expect("mark");
        db.backup_mark_sent("nas", "videos/b/1.mp4", 30, Some(500), 7)
            .await
            .expect("mark");
        db.backup_mark_sent("s3", "videos/a/1.mp4", 10, Some(1_000), 8)
            .await
            .expect("mark");
        // Upsert: same path, new size.
        db.backup_mark_sent("nas", "videos/a/2.mp4", 25, Some(2_000), 9)
            .await
            .expect("mark");
        let under = db
            .backup_sent_under("nas", "videos/a/")
            .await
            .expect("under");
        assert_eq!(under.len(), 2);
        assert_eq!(under.get("videos/a/2.mp4"), Some(&25));
        assert_eq!(
            db.backup_sent_before("nas", "videos/", 1_500)
                .await
                .expect("before"),
            vec!["videos/b/1.mp4".to_owned(), "videos/a/1.mp4".to_owned()]
        );
        assert_eq!(
            db.backup_sent_oldest("nas", "videos/", 1)
                .await
                .expect("oldest"),
            vec![("videos/b/1.mp4".to_owned(), 30)]
        );
        assert_eq!(
            db.backup_totals("nas", "videos/").await.expect("totals"),
            (3, 65)
        );
        db.backup_add_deletes(
            "nas",
            &["videos/a/1.mp4".to_owned(), "videos/zz.mp4".to_owned()],
            11,
        )
        .await
        .expect("deletes");
        assert_eq!(
            db.backup_pending_deletes("nas", 10).await.expect("pending"),
            vec!["videos/a/1.mp4".to_owned()]
        );
        db.backup_deleted("nas", "videos/a/1.mp4")
            .await
            .expect("deleted");
        assert!(
            db.backup_pending_deletes("nas", 10)
                .await
                .expect("pending")
                .is_empty()
        );
        assert_eq!(db.backup_totals("nas", "").await.expect("totals"), (2, 55));
        assert_eq!(db.backup_totals("s3", "").await.expect("totals"), (1, 10));
        assert_eq!(
            db.backup_sent_since("nas", "videos/", 6)
                .await
                .expect("since"),
            2
        );
        assert_eq!(
            db.backup_sent_since("nas", "videos/a/", 0)
                .await
                .expect("since"),
            1
        );
        db.backup_forget_job("nas").await.expect("forget");
        assert_eq!(db.backup_totals("nas", "").await.expect("totals"), (0, 0));
        assert_eq!(db.backup_totals("s3", "").await.expect("totals"), (1, 10));
    }

    #[tokio::test]
    async fn backup_exact_and_suffix_lookups() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        db.backup_mark_sent("j", "m/videos/a/d/1.mp4.rnvr", 7, Some(1), 1)
            .await
            .expect("mark");
        db.backup_mark_sent("j", "m/videos/a/d/2.mp4", 8, Some(2), 1)
            .await
            .expect("mark");
        assert_eq!(
            db.backup_sent_size("j", "m/videos/a/d/1.mp4.rnvr")
                .await
                .expect("size"),
            Some(7)
        );
        assert_eq!(
            db.backup_sent_size("j", "m/videos/a/d/1.mp4")
                .await
                .expect("size"),
            None
        );
        db.backup_add_deletes_any_suffix(
            "j",
            &[
                "m/videos/a/d/1.mp4".to_owned(),
                "m/videos/a/d/2.mp4".to_owned(),
                "m/videos/a/d/3.mp4".to_owned(),
            ],
            5,
        )
        .await
        .expect("add");
        assert_eq!(
            db.backup_pending_count("j", "m/videos/a/")
                .await
                .expect("count"),
            2
        );
        assert_eq!(
            db.backup_pending_count("j", "m/videos/b/")
                .await
                .expect("count"),
            0
        );
        assert_eq!(
            db.backup_pending_count("autre", "").await.expect("count"),
            0
        );
    }

    #[tokio::test]
    async fn backup_prefix_is_not_a_pattern() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        db.backup_mark_sent("j", "videos/a_b/1.mp4", 1, None, 1)
            .await
            .expect("mark");
        db.backup_mark_sent("j", "videos/axb/1.mp4", 1, None, 1)
            .await
            .expect("mark");
        assert_eq!(
            db.backup_sent_under("j", "videos/a_b/")
                .await
                .expect("under")
                .len(),
            1
        );
        assert_eq!(
            db.backup_sent_under("j", "videos/a%")
                .await
                .expect("under")
                .len(),
            0
        );
    }

    #[tokio::test]
    async fn snapshot_to_writes_a_readable_copy() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        db.backup_mark_sent("j", "x", 1, None, 1)
            .await
            .expect("mark");
        let copy_dir = tempfile::tempdir().expect("tmp");
        let copy = copy_dir.path().join("rustnvr.db");
        db.snapshot_to(&copy).await.expect("snapshot");
        assert!(db.snapshot_to(&copy).await.is_err(), "never over a file");
        let reopened = Database::open(copy_dir.path()).await.expect("reopen");
        assert_eq!(
            reopened.backup_totals("j", "").await.expect("totals"),
            (1, 1)
        );
    }

    #[tokio::test]
    async fn usage_minutes_round_trip() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        let mp = |mean, peak| Some(MeanPeak { mean, peak });
        let server = UsageMinute {
            minute_ms: 60_000,
            scope: String::new(),
            cpu: mp(12.5, 40.0),
            mem: mp(5e8, 6e8),
            gpu: mp(3.0, 9.0),
            host_cpu: mp(20.0, 55.0),
            host_mem: mp(1e9, 1.2e9),
            net_rx: mp(8000.0, 12_000.0),
            net_tx: mp(600.0, 40_000.0),
            ..UsageMinute::default()
        };
        let garage = UsageMinute {
            minute_ms: 60_000,
            scope: "garage".into(),
            cpu: mp(2.0, 4.5),
            kbps: mp(2048.0, 3000.0),
            ai_count: 3,
            ai_ms: 540.0,
            ..UsageMinute::default()
        };
        db.insert_usage(&[server.clone(), garage.clone()])
            .await
            .expect("insert");
        // The same minute again replaces it.
        let later = UsageMinute {
            minute_ms: 120_000,
            ..garage.clone()
        };
        db.insert_usage(std::slice::from_ref(&later))
            .await
            .expect("insert");
        assert_eq!(
            db.usage_since(0).await.expect("read"),
            [server, garage, later.clone()]
        );
        assert_eq!(db.delete_usage_before(120_000).await.expect("purge"), 2);
        assert_eq!(db.usage_since(0).await.expect("read"), [later]);
    }

    fn cam(id: &str) -> CameraId {
        CameraId::new(id).expect("id")
    }

    /// The checksum of each migration is kept in the databases: built from
    /// CRLF files (a Windows checkout), the program refuses every existing
    /// database. See .gitattributes.
    #[test]
    fn migrations_are_built_with_lf_line_endings() {
        for m in sqlx::migrate!("./migrations").iter() {
            assert!(
                !m.sql.as_str().contains('\r'),
                "migration {} has CRLF line endings: rebuild from an LF checkout",
                m.version
            );
        }
    }

    #[tokio::test]
    async fn events_round_trip_and_retention() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        let a = cam("a");
        let mut e1 = db
            .start_event(&a, EventKind::Motion, 1_000, 0.1, &["Allée".into()])
            .await
            .expect("start");
        e1.end_ms = Some(5_000);
        e1.score = 0.4;
        db.update_event(&e1).await.expect("update");
        db.set_thumbnail(&e1, b"\xff\xd8jpeg").await.expect("thumb");
        let person = DetectedObject {
            label: "person".into(),
            score: 0.9,
            bbox: Some([0.1, 0.2, 0.3, 0.4]),
            zone: Some("Allée".into()),
            plate: None,
            plate_owner: None,
            by_camera: false,
            parked: false,
        };
        db.set_objects(e1.id, std::slice::from_ref(&person))
            .await
            .expect("objects");
        assert_eq!(
            db.event(e1.id)
                .await
                .expect("event")
                .expect("e1")
                .description,
            None
        );
        db.set_description(e1.id, Some("Une personne sonne."))
            .await
            .expect("description");
        assert_eq!(
            db.event(e1.id)
                .await
                .expect("event")
                .expect("e1")
                .description
                .as_deref(),
            Some("Une personne sonne.")
        );
        let e2 = db
            .start_event(&cam("b"), EventKind::Motion, 10_000, 0.2, &[])
            .await
            .expect("start");

        let all = db
            .events(&EventFilter {
                cameras: None,
                camera: None,
                from_ms: 0,
                to_ms: 20_000,
                limit: 10,
                objects: None,
                zones: None,
                plate: None,
                person: None,
            })
            .await
            .expect("list");
        assert_eq!(
            all.iter().map(|e| e.id).collect::<Vec<_>>(),
            vec![e2.id, e1.id]
        );
        assert_eq!(all[1].zones, vec!["Allée".to_owned()]);
        assert_eq!(all[1].objects, vec![person]);
        assert!(all[0].objects.is_empty());
        assert!(all[1].has_thumbnail && (all[1].score - 0.4).abs() < 1e-6);
        // Searched by object and by zone, on the server.
        let search = |objects: Option<&[&str]>, zones: Option<&[&str]>| EventFilter {
            cameras: None,
            camera: None,
            from_ms: 0,
            to_ms: 20_000,
            limit: 10,
            objects: objects.map(|o| o.iter().map(|s| (*s).to_owned()).collect()),
            zones: zones.map(|z| z.iter().map(|s| (*s).to_owned()).collect()),
            plate: None,
            person: None,
        };
        let ids = |list: Vec<DetectionEvent>| list.iter().map(|e| e.id).collect::<Vec<_>>();
        let found = db
            .events(&search(Some(&["person", "dog"]), None))
            .await
            .expect("objects");
        assert_eq!(ids(found), vec![e1.id]);
        let found = db
            .events(&search(Some(&["car"]), None))
            .await
            .expect("objects");
        assert!(found.is_empty());
        let found = db
            .events(&search(None, Some(&["Allée"])))
            .await
            .expect("zones");
        assert_eq!(ids(found), vec![e1.id]);
        let found = db
            .events(&search(None, Some(&["Garage"])))
            .await
            .expect("zones");
        assert!(found.is_empty());
        // By a part of a plate read on a vehicle of the event.
        let car = DetectedObject {
            label: "car".into(),
            score: 0.8,
            bbox: Some([0.5, 0.5, 0.9, 0.9]),
            zone: None,
            plate: Some("AB123CD".into()),
            plate_owner: None,
            by_camera: false,
            parked: false,
        };
        db.set_objects(e2.id, &[car]).await.expect("objects");
        let by_plate = |plate: &str| EventFilter {
            plate: Some(plate.to_owned()),
            ..search(None, None)
        };
        let found = db.events(&by_plate("123C")).await.expect("plate");
        assert_eq!(ids(found), vec![e2.id]);
        let found = db.events(&by_plate("ZZ999")).await.expect("plate");
        assert!(found.is_empty());
        // A wildcard is never a search.
        let found = db.events(&by_plate("%")).await.expect("plate");
        assert!(found.is_empty());
        // Ongoing events overlap any later period.
        let later = db
            .events(&EventFilter {
                cameras: None,
                camera: Some(cam("b")),
                from_ms: 50_000,
                to_ms: 60_000,
                limit: 10,
                objects: None,
                zones: None,
                plate: None,
                person: None,
            })
            .await
            .expect("list");
        assert_eq!(later.len(), 1);
        // Overlap: [1000, 5000] is in [4000, 4500).
        let mid = db
            .events(&EventFilter {
                cameras: None,
                camera: Some(a.clone()),
                from_ms: 4_000,
                to_ms: 4_500,
                limit: 10,
                objects: None,
                zones: None,
                plate: None,
                person: None,
            })
            .await
            .expect("list");
        assert_eq!(mid.len(), 1);

        let thumb = db.thumbnail_path(e1.id).await.expect("path").expect("some");
        assert!(thumb.is_file());
        assert_eq!(db.delete_events_before(9_000).await.expect("delete"), 1);
        assert!(!thumb.exists());
        assert!(db.event(e1.id).await.expect("get").is_none());
        db.close().await;

        // Reopening closes the event left ongoing.
        let db = Database::open(dir.path()).await.expect("reopen");
        let e2 = db.event(e2.id).await.expect("get").expect("some");
        assert_eq!(e2.end_ms, Some(10_000));
    }

    #[tokio::test]
    async fn segment_index() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        let seg = |dest: &str, file: &str, start: i64| SegmentRecord {
            destination: dest.into(),
            camera: "a".into(),
            day: "2026-11-02".into(),
            file: file.into(),
            start_ms: start,
            end_ms: start + 60_000,
            bytes: 100,
        };
        db.upsert_segment(&seg("local", "s1.mp4", 0))
            .await
            .expect("insert");
        db.upsert_segment(&seg("nas", "s1.mp4", 0))
            .await
            .expect("insert");
        db.upsert_segment(&seg("local", "s2.mp4", 60_000))
            .await
            .expect("insert");
        db.upsert_segment(&seg("local", "s2.mp4", 60_000))
            .await
            .expect("upsert");
        let found = db.segments("a", 30_000, 70_000).await.expect("query");
        assert_eq!(
            found
                .iter()
                .map(|s| (s.destination.as_str(), s.file.as_str()))
                .collect::<Vec<_>>(),
            vec![("local", "s1.mp4"), ("nas", "s1.mp4"), ("local", "s2.mp4")]
        );
        assert!(
            db.segments("a", 120_000, 130_000)
                .await
                .expect("q")
                .is_empty()
        );
        let mut totals = db.segment_totals().await.expect("totals");
        totals.sort_by(|a, b| a.destination.cmp(&b.destination));
        let total = |dest: &str, segments, bytes, newest_ms| SegmentTotal {
            destination: dest.into(),
            camera: "a".into(),
            day: "2026-11-02".into(),
            segments,
            bytes,
            oldest_ms: 0,
            newest_ms,
        };
        assert_eq!(
            totals,
            vec![total("local", 2, 200, 60_000), total("nas", 1, 100, 0)]
        );
        db.delete_segment("local", "a", "s2.mp4")
            .await
            .expect("delete");
        assert_eq!(db.destination_segments("local").await.expect("q").len(), 1);
        assert_eq!(
            db.retain_destinations(&["local".into()])
                .await
                .expect("retain"),
            1
        );
        assert!(db.destination_segments("nas").await.expect("q").is_empty());
    }

    #[tokio::test]
    async fn users_and_sessions() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        assert!(
            db.create_user("alice", "h1", "admin", 1)
                .await
                .expect("create")
        );
        assert!(
            !db.create_user("alice", "h2", "viewer", 2)
                .await
                .expect("dup"),
            "taken"
        );
        assert_eq!(
            db.user_secret("alice").await.expect("get"),
            Some(("h1".into(), "admin".into()))
        );
        db.create_session("t1", "alice", 10, 100)
            .await
            .expect("session");
        assert_eq!(
            db.session_user("t1", 50).await.expect("s"),
            Some(("alice".into(), "admin".into(), None))
        );
        assert_eq!(
            db.session_user("t1", 100).await.expect("s"),
            None,
            "expired"
        );
        assert!(
            db.update_user("alice", None, Some("viewer"))
                .await
                .expect("update")
        );
        assert_eq!(
            db.session_user("t1", 50).await.expect("s").map(|u| u.1),
            Some("viewer".into())
        );
        assert_eq!(db.purge_sessions(100).await.expect("purge"), 1);
        db.create_session("t2", "alice", 10, 100)
            .await
            .expect("session");
        assert!(db.delete_user("alice").await.expect("delete"));
        assert_eq!(
            db.session_user("t2", 50).await.expect("s"),
            None,
            "sessions removed"
        );
        assert!(db.users().await.expect("list").is_empty());
    }

    #[tokio::test]
    async fn the_seen_version_is_kept_per_account() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        assert!(db.create_user("bob", "h", "viewer", 1).await.expect("new"));
        assert_eq!(db.user_seen_version("bob").await.expect("none"), Some(None));
        assert_eq!(db.user_seen_version("nobody").await.expect("unknown"), None);
        assert!(
            db.set_user_seen_version("bob", "2026.12.02")
                .await
                .expect("set")
        );
        assert!(
            !db.set_user_seen_version("nobody", "2026.12.02")
                .await
                .expect("unknown")
        );
        assert_eq!(
            db.user_seen_version("bob").await.expect("seen"),
            Some(Some("2026.12.02".to_owned()))
        );
    }

    #[tokio::test]
    async fn viewers_can_be_limited_to_some_cameras() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        assert!(db.create_user("bob", "h", "viewer", 1).await.expect("new"));
        assert_eq!(db.user_cameras("bob").await.expect("all"), None);
        let only = vec!["jardin".to_owned()];
        assert!(db.set_user_cameras("bob", Some(&only)).await.expect("set"));
        assert!(!db.set_user_cameras("nobody", None).await.expect("unknown"));
        assert_eq!(
            db.user_cameras("bob").await.expect("some"),
            Some(only.clone())
        );
        assert_eq!(
            db.users().await.expect("list")[0].cameras,
            Some(only.clone())
        );
        db.create_session("t", "bob", 10, 100)
            .await
            .expect("session");
        assert_eq!(
            db.session_user("t", 50).await.expect("s").map(|u| u.2),
            Some(Some(only.clone()))
        );

        // Events of the other cameras are left out, the limit counting the rest.
        for (camera, start) in [("jardin", 1_000), ("garage", 2_000), ("jardin", 3_000)] {
            db.start_event(&cam(camera), EventKind::Motion, start, 0.1, &[])
                .await
                .expect("event");
        }
        let seen = |cameras: Option<Vec<String>>, limit| {
            let db = db.clone();
            async move {
                db.events(&EventFilter {
                    camera: None,
                    cameras,
                    from_ms: 0,
                    to_ms: 10_000,
                    limit,
                    objects: None,
                    zones: None,
                    plate: None,
                    person: None,
                })
                .await
                .expect("events")
                .iter()
                .map(|e| (e.camera.to_string(), e.start_ms))
                .collect::<Vec<_>>()
            }
        };
        assert_eq!(seen(None, 10).await.len(), 3);
        assert_eq!(
            seen(Some(only), 2).await,
            vec![("jardin".to_owned(), 3_000), ("jardin".to_owned(), 1_000)]
        );
        assert!(seen(Some(Vec::new()), 10).await.is_empty(), "no camera");

        assert!(db.set_user_cameras("bob", None).await.expect("all again"));
        assert_eq!(db.user_cameras("bob").await.expect("all"), None);
    }

    #[tokio::test]
    async fn the_right_to_talk_is_kept_per_account() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        assert!(db.create_user("bob", "h", "viewer", 1).await.expect("new"));
        assert!(!db.user_talk("bob").await.expect("no right at first"));
        assert!(!db.users().await.expect("list")[0].talk);
        assert!(db.set_user_talk("bob", true).await.expect("given"));
        assert!(db.user_talk("bob").await.expect("right"));
        assert!(db.users().await.expect("list")[0].talk);
        assert!(!db.set_user_talk("nobody", true).await.expect("unknown"));
        assert!(!db.user_talk("nobody").await.expect("unknown"));
        assert!(db.set_user_talk("bob", false).await.expect("taken"));
        assert!(!db.user_talk("bob").await.expect("no right"));
    }

    #[tokio::test]
    async fn a_copied_camera_is_seen_by_the_viewers_of_its_source() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        for name in ["all", "jardin", "garage", "both"] {
            assert!(db.create_user(name, "h", "viewer", 1).await.expect("new"));
        }
        let set = |cams: &[&str]| cams.iter().map(|c| (*c).to_owned()).collect::<Vec<_>>();
        db.set_user_cameras("jardin", Some(&set(&["jardin"])))
            .await
            .expect("jardin");
        db.set_user_cameras("garage", Some(&set(&["garage"])))
            .await
            .expect("garage");
        db.set_user_cameras("both", Some(&set(&["jardin", "jardin-2"])))
            .await
            .expect("both");
        assert_eq!(
            db.copy_camera_access("jardin", "jardin-2")
                .await
                .expect("copy"),
            1
        );
        assert_eq!(db.user_cameras("all").await.expect("all"), None);
        assert_eq!(
            db.user_cameras("jardin").await.expect("jardin"),
            Some(set(&["jardin", "jardin-2"]))
        );
        assert_eq!(
            db.user_cameras("garage").await.expect("garage"),
            Some(set(&["garage"]))
        );
        assert_eq!(
            db.user_cameras("both").await.expect("both"),
            Some(set(&["jardin", "jardin-2"]))
        );
    }

    #[tokio::test]
    async fn activity_log_pages_and_is_purged() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        for (at, user, action, status) in [
            (10, Some("alice"), "login", 200),
            (20, None, "login_failed", 401),
            (30, Some("alice"), "PUT /settings", 200),
            (40, Some("bob"), "POST /cameras/jardin/export", 200),
        ] {
            db.add_audit(at, user, "192.0.2.7", action, status)
                .await
                .expect("add");
        }
        let page = db.audit(None, 3, None).await.expect("page");
        assert_eq!(
            page.iter().map(|e| e.at_ms).collect::<Vec<_>>(),
            [40, 30, 20]
        );
        assert_eq!((page[2].username.as_deref(), page[2].status), (None, 401));
        let next = db.audit(Some(page[2].id), 3, None).await.expect("next");
        assert_eq!(next.len(), 1);
        assert_eq!(
            (next[0].username.as_deref(), next[0].action.as_str()),
            (Some("alice"), "login")
        );
        // Older than 15 ms goes, then everything but the 2 most recent.
        assert_eq!(db.purge_audit(15, 100).await.expect("old"), 1);
        assert_eq!(db.purge_audit(0, 2).await.expect("many"), 1);
        let left = db.audit(None, 10, None).await.expect("left");
        assert_eq!(left.iter().map(|e| e.at_ms).collect::<Vec<_>>(), [40, 30]);
    }

    #[tokio::test]
    async fn crossings_round_trip() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        db.add_crossing("jardin", "portail", true, 1_000)
            .await
            .expect("add");
        db.add_crossing("jardin", "portail", false, 2_000)
            .await
            .expect("add");
        db.add_crossing("entree", "porte", true, 9_000)
            .await
            .expect("add");
        let got = db.crossings(0, 5_000).await.expect("list");
        assert_eq!(
            got,
            vec![
                ("jardin".to_owned(), "portail".to_owned(), true, 1_000),
                ("jardin".to_owned(), "portail".to_owned(), false, 2_000),
            ]
        );
        assert_eq!(
            db.line_crossings_since("jardin", "portail", 1_500)
                .await
                .expect("line"),
            vec![false]
        );
        assert_eq!(
            db.presence_reset("jardin", "portail").await.expect("reset"),
            None
        );
        db.set_presence_reset("jardin", "portail", 3_000)
            .await
            .expect("set");
        db.set_presence_reset("jardin", "portail", 4_000)
            .await
            .expect("again");
        assert_eq!(
            db.presence_reset("jardin", "portail").await.expect("reset"),
            Some(4_000)
        );
        assert_eq!(db.delete_crossings_before(5_000).await.expect("purge"), 2);
        assert_eq!(db.crossings(0, 10_000).await.expect("list").len(), 1);
    }

    #[tokio::test]
    async fn protected_ranges_round_trip() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        let a = db
            .protect("jardin", 1_000, 61_000, "colis", 5)
            .await
            .expect("protect");
        let b = db
            .protect("entree", 2_000, 3_000, "", 6)
            .await
            .expect("protect");
        let all = db.protected_ranges().await.expect("list");
        assert_eq!(all, vec![b.clone(), a.clone()]);
        assert!(db.unprotect(b.id).await.expect("unprotect"));
        assert!(!db.unprotect(b.id).await.expect("again"));
        assert_eq!(db.protected_ranges().await.expect("list"), vec![a]);
    }

    #[tokio::test]
    async fn events_left_open_end_when_rustnvr_was_last_seen() {
        let dir = tempfile::tempdir().expect("tmp");
        {
            let db = Database::open(dir.path()).await.expect("open");
            db.start_event(&cam("a"), EventKind::Motion, 10_000, 0.1, &[])
                .await
                .expect("start");
            db.start_event(&cam("b"), EventKind::Motion, 50_000, 0.1, &[])
                .await
                .expect("start");
        }
        // Stopped abruptly; last seen running at 30 s.
        let db = Database::open_after(dir.path(), Some(30_000))
            .await
            .expect("reopen");
        let all = db
            .events(&EventFilter {
                camera: None,
                cameras: None,
                from_ms: 0,
                to_ms: 100_000,
                limit: 10,
                objects: None,
                zones: None,
                plate: None,
                person: None,
            })
            .await
            .expect("list");
        let end = |camera: &str| {
            all.iter()
                .find(|e| e.camera.as_str() == camera)
                .and_then(|e| e.end_ms)
        };
        assert_eq!(end("a"), Some(30_000));
        // Started after the last sign of life: ends at its start.
        assert_eq!(end("b"), Some(50_000));
    }

    #[tokio::test]
    async fn bookmarks_round_trip() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        let a = db
            .add_bookmark("jardin", 2_000, "Livraison colis", Some("alice"), 9)
            .await
            .expect("add");
        db.add_bookmark("portail", 1_000, "Facteur", None, 9)
            .await
            .expect("add");
        db.add_bookmark("jardin", 5_000, "Plus tard", None, 9)
            .await
            .expect("add");
        let day = db.bookmarks(0, 5_000, None, 100).await.expect("list");
        assert_eq!(
            day.iter().map(|b| b.note.as_str()).collect::<Vec<_>>(),
            ["Facteur", "Livraison colis"]
        );
        let garden = db
            .bookmarks(0, 10_000, Some("jardin"), 100)
            .await
            .expect("list");
        assert_eq!(garden.len(), 2);
        assert_eq!(db.bookmark(a.id).await.expect("get"), Some(a.clone()));
        assert_eq!(a.author.as_deref(), Some("alice"));
        assert!(db.delete_bookmark(a.id).await.expect("delete"));
        assert!(!db.delete_bookmark(a.id).await.expect("again"));
        assert_eq!(db.bookmark(a.id).await.expect("get"), None);
    }

    #[tokio::test]
    async fn faces_people_and_embeddings() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        assert!(db.people().await.expect("empty").is_empty());
        let p = db.create_person("Papa", 1_000).await.expect("create");
        assert_eq!(p.faces, 0);
        let emb = vec![0.1_f32; 128];
        let face_id = db
            .add_face(
                p.id,
                &emb,
                ".faces/a.jpg",
                "jardin",
                "2026-12-30",
                "x.jpg",
                2_000,
                2_100,
            )
            .await
            .expect("add")
            .expect("id");
        // A face on a missing person is refused.
        assert!(
            db.add_face(
                9999,
                &emb,
                ".faces/b.jpg",
                "jardin",
                "2026-12-30",
                "y.jpg",
                3_000,
                3_100
            )
            .await
            .expect("add")
            .is_none()
        );
        let people = db.people().await.expect("list");
        assert_eq!(people.len(), 1);
        assert_eq!(people[0].faces, 1);
        assert_eq!(people[0].thumbnail_face, Some(face_id));
        // The embedding round-trips through the blob.
        let faces = db.person_faces(p.id).await.expect("faces");
        assert_eq!(faces.len(), 1);
        assert_eq!(faces[0].embedding.len(), 128);
        assert!((faces[0].embedding[0] - 0.1).abs() < 1e-6);
        assert_eq!(db.all_faces().await.expect("all").len(), 1);
        // Rename and delete.
        assert!(db.rename_person(p.id, "Maman").await.expect("rename"));
        assert!(!db.rename_person(9999, "x").await.expect("none"));
        assert_eq!(db.delete_person(p.id, true).await.expect("delete"), 0);
        assert!(db.people().await.expect("empty again").is_empty());
        // The cascade removed the faces too.
        assert!(db.all_faces().await.expect("none").is_empty());
        // Their files are remembered until they are really deleted.
        let left = db.thumbnails_to_delete().await.expect("left");
        assert_eq!(left, [".faces/a.jpg"]);
        db.thumbnail_deleted(".faces/a.jpg").await.expect("done");
        assert!(db.thumbnails_to_delete().await.expect("left").is_empty());
        // An identifier is never given again: sensors may still carry it.
        let next = db.create_person("Julie", 2_000).await.expect("create");
        assert!(next.id > p.id);
        let mut known = db.known_people().await.expect("known");
        known.sort_unstable();
        assert_eq!(known, [p.id, next.id]);
    }

    #[tokio::test]
    async fn a_removed_person_can_be_forgotten_by_the_events() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        let mut events = Vec::new();
        for (at, name) in [(1, "Julie"), (2, "Julie"), (3, "Paul")] {
            let id = sqlx::query_scalar::<_, i64>(
                "INSERT INTO events (camera, kind, start_ms, score, person, person_score) \
                 VALUES ('jardin', 'motion', ?, 0.5, ?, 0.7) RETURNING id",
            )
            .bind(at)
            .bind(name)
            .fetch_one(&db.pool)
            .await
            .expect("event");
            events.push(id);
        }
        let names = || async {
            sqlx::query_scalar::<_, Option<String>>("SELECT person FROM events ORDER BY start_ms")
                .fetch_all(&db.pool)
                .await
                .expect("names")
                .into_iter()
                .map(Option::unwrap_or_default)
                .collect::<Vec<_>>()
        };
        let julie = db.create_person("Julie", 1).await.expect("create");
        // Renamed: the past events follow, and keep their score.
        assert!(db.rename_person(julie.id, "Julia").await.expect("rename"));
        assert_eq!(names().await, ["Julia", "Julia", "Paul"]);
        // Someone else of the same name: their events are left alone.
        let other = db.create_person("Julia", 2).await.expect("create");
        assert_eq!(db.delete_person(other.id, true).await.expect("delete"), 0);
        assert_eq!(names().await, ["Julia", "Julia", "Paul"]);
        // Kept unless asked.
        let paul = db.create_person("Paul", 3).await.expect("create");
        assert_eq!(db.delete_person(paul.id, false).await.expect("delete"), 0);
        assert_eq!(db.delete_person(julie.id, true).await.expect("delete"), 2);
        assert_eq!(names().await, ["", "", "Paul"]);
        let scores: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM events WHERE person_score IS NOT NULL")
                .fetch_one(&db.pool)
                .await
                .expect("scores");
        assert_eq!(scores, 1);
    }

    #[tokio::test]
    async fn overview_hidden_round_trip() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        assert!(db.overview_hidden().await.expect("empty").is_empty());
        let hidden = vec!["trackmix-zoom".to_owned(), "cave".to_owned()];
        db.set_overview_hidden(&hidden).await.expect("set");
        assert_eq!(
            db.overview_hidden().await.expect("read"),
            ["cave", "trackmix-zoom"]
        );
        db.set_overview_hidden(&[]).await.expect("clear");
        assert!(db.overview_hidden().await.expect("read").is_empty());
    }

    #[tokio::test]
    async fn camera_order_round_trip() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        assert!(db.camera_order().await.expect("empty").is_empty());
        let order = vec![
            "portail".to_owned(),
            "jardin".to_owned(),
            "garage".to_owned(),
        ];
        db.set_camera_order(&order).await.expect("set");
        assert_eq!(db.camera_order().await.expect("get"), order);
        db.set_camera_order(&order[1..]).await.expect("replace");
        assert_eq!(db.camera_order().await.expect("get"), &order[1..]);
        db.set_camera_order(&[]).await.expect("clear");
        assert!(db.camera_order().await.expect("get").is_empty());
    }

    #[tokio::test]
    async fn two_step_login_and_api_tokens() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        assert!(db.create_user("anne", "h", "admin", 1).await.expect("user"));
        assert_eq!(db.user_totp("anne").await.expect("none"), None);

        // On, with two recovery codes; each step and each code works once.
        let codes = ["c1".to_owned(), "c2".to_owned()];
        assert!(
            db.set_user_totp("anne", Some("SECRET"), &codes)
                .await
                .expect("on")
        );
        assert_eq!(
            db.user_totp("anne").await.expect("on").as_deref(),
            Some("SECRET")
        );
        assert!(db.users().await.expect("users")[0].totp);
        assert!(db.use_totp_step("anne", 100).await.expect("step"));
        assert!(!db.use_totp_step("anne", 100).await.expect("again"));
        assert!(!db.use_totp_step("anne", 99).await.expect("older"));
        assert!(db.use_totp_step("anne", 101).await.expect("next"));
        assert!(db.use_recovery_code("anne", "c1").await.expect("code"));
        assert!(!db.use_recovery_code("anne", "c1").await.expect("used"));
        assert_eq!(db.recovery_codes_left("anne").await.expect("left"), 1);
        // Off: secret and codes forgotten.
        assert!(db.set_user_totp("anne", None, &[]).await.expect("off"));
        assert_eq!(db.user_totp("anne").await.expect("off"), None);
        assert_eq!(db.recovery_codes_left("anne").await.expect("left"), 0);
        assert!(!db.use_totp_step("anne", 200).await.expect("no secret"));

        // Tokens: found by their hash, revoked by their account only.
        let id = db
            .create_api_token("anne", "Home Assistant", "hash1", true, 5)
            .await
            .expect("token");
        let user = db
            .api_token_user("hash1")
            .await
            .expect("get")
            .expect("found");
        assert_eq!(
            (user.username.as_str(), user.role.as_str()),
            ("anne", "admin")
        );
        assert!(user.read_only && user.last_used_ms.is_none());
        db.touch_api_token(id, 9).await.expect("touch");
        let list = db.api_tokens("anne").await.expect("list");
        assert_eq!((list.len(), list[0].last_used_ms), (1, Some(9)));
        assert!(!db.delete_api_token("bob", id).await.expect("not bob's"));
        assert!(db.delete_api_token("anne", id).await.expect("revoke"));
        assert_eq!(db.api_token_user("hash1").await.expect("gone"), None);

        // Removing the account removes its tokens.
        db.create_api_token("anne", "script", "hash2", false, 6)
            .await
            .expect("token");
        assert!(db.delete_user("anne").await.expect("delete"));
        assert_eq!(db.api_token_user("hash2").await.expect("gone"), None);
    }

    #[tokio::test]
    async fn a_new_password_revokes_the_tokens_of_its_account() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        for (user, token, session) in [("anne", "ta", "sa"), ("bob", "tb", "sb")] {
            assert!(db.create_user(user, "h", "admin", 1).await.expect("user"));
            db.create_api_token(user, "Home Assistant", token, true, 2)
                .await
                .expect("token");
            db.create_session(session, user, 2, 100)
                .await
                .expect("session");
        }
        let valid = async |token: &str, session: &str| {
            (
                db.api_token_user(token).await.expect("token").is_some(),
                db.session_user(session, 50)
                    .await
                    .expect("session")
                    .is_some(),
            )
        };

        // The role alone: nothing is revoked.
        assert!(
            db.update_user("anne", None, Some("viewer"))
                .await
                .expect("role")
        );
        assert_eq!(valid("ta", "sa").await, (true, true));

        // A new password that keeps the tokens ends the sessions only.
        let keep = NewPassword {
            hash: "h2",
            revoke_tokens: false,
        };
        assert!(
            db.update_user("anne", Some(keep), None)
                .await
                .expect("keep")
        );
        assert_eq!(valid("ta", "sa").await, (true, false));
        assert_eq!(
            db.user_secret("anne").await.expect("secret"),
            Some(("h2".into(), "viewer".into()))
        );

        // And one that revokes them; the other account keeps everything.
        let revoke = NewPassword {
            hash: "h3",
            revoke_tokens: true,
        };
        assert!(
            db.update_user("anne", Some(revoke), None)
                .await
                .expect("revoke")
        );
        assert_eq!(valid("ta", "sa").await, (false, false));
        assert_eq!(valid("tb", "sb").await, (true, true));
        assert!(
            !db.update_user("carl", Some(revoke), None)
                .await
                .expect("unknown")
        );
    }

    #[tokio::test]
    async fn wall_settings_round_trip() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        assert_eq!(db.wall_settings().await.expect("empty"), None);
        db.set_wall_settings(r#"{"cameras":["a"]}"#)
            .await
            .expect("set");
        db.set_wall_settings(r#"{"cameras":["b"]}"#)
            .await
            .expect("replace");
        assert_eq!(
            db.wall_settings().await.expect("get").as_deref(),
            Some(r#"{"cameras":["b"]}"#)
        );
    }

    #[tokio::test]
    async fn journeys_group_events() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        assert_eq!(db.journey_settings().await.expect("empty"), None);
        db.set_journey_settings(r#"{"links":[]}"#)
            .await
            .expect("set");
        assert_eq!(
            db.journey_settings().await.expect("get").as_deref(),
            Some(r#"{"links":[]}"#)
        );
        let a = db
            .start_event(&cam("sonnette"), EventKind::Motion, 1_000, 0.2, &[])
            .await
            .expect("a");
        let b = db
            .start_event(&cam("entree"), EventKind::Motion, 9_000, 0.2, &[])
            .await
            .expect("b");
        let other = db
            .start_event(&cam("jardin"), EventKind::Motion, 5_000, 0.2, &[])
            .await
            .expect("other");
        db.set_journey(&[a.id, b.id], a.id).await.expect("join");
        let journey = db.journey_events(a.id).await.expect("journey");
        let cams: Vec<&str> = journey.iter().map(|e| e.camera.as_str()).collect();
        assert_eq!(cams, ["sonnette", "entree"]);
        assert!(journey.iter().all(|e| e.journey == Some(a.id)));
        assert_eq!(
            db.event(other.id)
                .await
                .expect("get")
                .expect("some")
                .journey,
            None
        );
        assert!(db.journey_events(other.id).await.expect("none").is_empty());
    }

    #[tokio::test]
    async fn deleting_an_event_keeps_its_journey_together() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        let mut ids = Vec::new();
        for (camera, start) in [("sonnette", 1_000), ("entree", 9_000), ("garage", 20_000)] {
            let mut e = db
                .start_event(&cam(camera), EventKind::Motion, start, 0.2, &[])
                .await
                .expect("start");
            e.end_ms = Some(start + 5_000);
            db.update_event(&e).await.expect("end");
            ids.push(e.id);
        }
        db.set_journey(&ids, ids[0]).await.expect("join");
        let ongoing = db
            .start_event(&cam("jardin"), EventKind::Motion, 30_000, 0.2, &[])
            .await
            .expect("ongoing");
        assert_eq!(
            db.delete_event(ongoing.id).await.expect("del"),
            EventDeletion::Ongoing
        );
        assert_eq!(
            db.delete_event(999).await.expect("del"),
            EventDeletion::Missing
        );

        // The first one goes: the journey is named after the next one.
        assert_eq!(
            db.delete_event(ids[0]).await.expect("del"),
            EventDeletion::Deleted
        );
        assert!(db.event(ids[0]).await.expect("get").is_none());
        let journey = db.journey_events(ids[1]).await.expect("journey");
        assert_eq!(journey.len(), 2);
        // One event left: no journey any more.
        assert_eq!(
            db.delete_event(ids[2]).await.expect("del"),
            EventDeletion::Deleted
        );
        let left = db.event(ids[1]).await.expect("get").expect("kept");
        assert_eq!(left.journey, None);
    }

    #[tokio::test]
    async fn deletes_a_selection_of_events() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        /// Camera, kind, start, zones, recognized label.
        type Spec = (
            &'static str,
            EventKind,
            i64,
            &'static [&'static str],
            Option<&'static str>,
        );
        let specs: [Spec; 6] = [
            ("garage", EventKind::Motion, 1_000, &["Allée"], None),
            ("garage", EventKind::Motion, 2_000, &[], Some("person")),
            ("garage", EventKind::Manual, 3_000, &[], None),
            ("jardin", EventKind::Motion, 4_000, &[], None),
            ("jardin", EventKind::Motion, 5_000, &[], Some("car")),
            ("garage", EventKind::Motion, 50_000, &[], None),
        ];
        let mut ids = Vec::new();
        for (camera, kind, start, zones, label) in specs {
            let zones: Vec<String> = zones.iter().map(|z| (*z).to_owned()).collect();
            let mut e = db
                .start_event(&cam(camera), kind, start, 0.2, &zones)
                .await
                .expect("start");
            e.end_ms = Some(start + 500);
            db.update_event(&e).await.expect("end");
            db.set_thumbnail(&e, b"\xff\xd8jpeg").await.expect("thumb");
            if let Some(label) = label {
                let object = DetectedObject {
                    label: label.into(),
                    score: 0.9,
                    bbox: None,
                    zone: None,
                    plate: None,
                    plate_owner: None,
                    by_camera: false,
                    parked: false,
                };
                db.set_objects(e.id, std::slice::from_ref(&object))
                    .await
                    .expect("objects");
            }
            ids.push(e.id);
        }
        // A journey across garage (deleted below) and jardin (kept).
        db.set_journey(&[ids[0], ids[3], ids[4]], ids[0])
            .await
            .expect("join");
        let ongoing = db
            .start_event(&cam("garage"), EventKind::Motion, 6_000, 0.2, &[])
            .await
            .expect("ongoing");
        let all = EventSelection {
            from_ms: 0,
            to_ms: 10_000,
            ..EventSelection::default()
        };
        assert_eq!(
            db.count_selected_events(&all).await.expect("count"),
            SelectedEvents {
                finished: 5,
                ongoing: 1
            }
        );
        let count = |s: EventSelection| {
            let db = &db;
            async move { db.count_selected_events(&s).await.expect("count").finished }
        };
        let garage = Some(cam("garage"));
        assert_eq!(
            count(EventSelection {
                camera: garage.clone(),
                ..all.clone()
            })
            .await,
            3
        );
        assert_eq!(
            count(EventSelection {
                kind: Some(EventKind::Manual),
                ..all.clone()
            })
            .await,
            1
        );
        assert_eq!(
            count(EventSelection {
                objects: Some(vec!["car".into(), "dog".into()]),
                ..all.clone()
            })
            .await,
            1
        );
        assert_eq!(
            count(EventSelection {
                zones: Some(vec!["Allée".into()]),
                ..all.clone()
            })
            .await,
            1
        );
        assert_eq!(
            count(EventSelection {
                keep_recognized: true,
                ..all.clone()
            })
            .await,
            3
        );
        // Events ticked one by one: the ongoing one is never taken, an
        // unknown id takes nothing, an empty list nothing at all.
        assert_eq!(
            count(EventSelection {
                ids: Some(vec![ids[1], ids[4], ongoing.id, 999_999]),
                ..all.clone()
            })
            .await,
            2
        );
        assert_eq!(
            count(EventSelection {
                ids: Some(Vec::new()),
                ..all.clone()
            })
            .await,
            0
        );

        // Garage, nothing recognized, before 10 s: the zone event and the
        // manual one; the person, the ongoing one and the later one stay.
        let deleted = db
            .delete_selected_events(&EventSelection {
                camera: garage,
                keep_recognized: true,
                ..all.clone()
            })
            .await
            .expect("delete");
        assert_eq!(deleted, 2);
        assert!(db.event(ids[0]).await.expect("get").is_none());
        assert!(db.event(ids[2]).await.expect("get").is_none());
        for kept in [ids[1], ids[3], ids[4], ids[5], ongoing.id] {
            assert!(db.event(kept).await.expect("get").is_some(), "{kept}");
        }
        assert!(
            !dir.path()
                .join("thumbnails/garage")
                .join(format!("{}.jpg", ids[0]))
                .exists()
        );
        // The journey is named after the first event left.
        let journey = db.journey_events(ids[3]).await.expect("journey");
        assert_eq!(journey.len(), 2);
        assert!(journey.iter().all(|e| e.journey == Some(ids[3])));
    }

    #[tokio::test]
    async fn motion_settings_round_trip() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = Database::open(dir.path()).await.expect("open");
        let s = MotionSettings {
            enabled: true,
            sensitivity: 70,
            zones: vec![MotionZone {
                name: "Allée".into(),
                points: vec![[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]],
                sensitivity: 40,
                objects: Vec::new(),
            }],
            objects: vec!["person".into()],
            masks: Vec::new(),
            lines: Vec::new(),
            schedule: Vec::new(),
            mute_notifications: false,
            timelapse: false,
            timelapses: Vec::new(),
            camera_photo: false,
            camera_photo_width: 1920,
            no_picture_check: false,
            ignore_specks: false,
            objects_required: false,
            drop_video_without_objects: false,
            onvif_detections: Vec::new(),
            detected_by: rustnvr_core::DetectedBy::Rustnvr,
            no_ai: false,
            keep_counts: false,
            confirm_people: false,
            ignore_parked: false,
            motion_while_turning: false,
            vision: false,
            vision_objects: Vec::new(),
            vision_check: false,
        };
        db.set_motion_settings(&cam("a"), &s).await.expect("set");
        db.set_motion_settings(&cam("a"), &s).await.expect("upsert");
        assert_eq!(db.motion_settings().await.expect("get").get("a"), Some(&s));
        db.delete_motion_settings(&cam("a")).await.expect("delete");
        assert!(db.motion_settings().await.expect("get").is_empty());
        // The JSON accepted by the API.
        let json = r#"{"enabled":true,"sensitivity":60,"zones":[{"name":"Z","points":[[0,0],[1,0],[0.5,1]],"sensitivity":40}]}"#;
        let parsed: MotionSettings = serde_json::from_str(json).expect("json");
        assert!(parsed.problems().is_empty());
        assert!(!parsed.mute_notifications);
        // Muted notifications are kept; unmuted, the field is not written,
        // so that an older version still reads the settings.
        let muted = MotionSettings {
            mute_notifications: true,
            ..s.clone()
        };
        db.set_motion_settings(&cam("b"), &muted)
            .await
            .expect("set");
        assert_eq!(
            db.motion_settings().await.expect("get").get("b"),
            Some(&muted)
        );
        assert!(!serde_json::to_string(&s).expect("json").contains("mute"));
    }
}
