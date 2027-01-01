//! Where each file goes on a target, under the origin of the installation.
//!
//! ```text
//! <origin>/rustnvr-backup.json                     manifest
//! <origin>/config/rustnvr-config-<stamp>.rnvrbak     configuration
//! <origin>/db/rustnvr-db-<stamp>.sqlite[.zst][.rnvr] database
//! <origin>/videos/<camera>/<day>/<file>[.zst][.rnvr] recordings
//! <origin>/images/<kind>/<path>[.zst][.rnvr]         pictures
//! ```
//!
//! Names stay readable (camera, day): that is what lets a job compare and
//! prune without decrypting anything.

use crate::Encoding;

/// Name of the manifest, at the root of the origin.
pub const MANIFEST: &str = "rustnvr-backup.json";
/// Every suffix a file may have been written with.
pub const SUFFIXES: [&str; 4] = ["", ".zst", ".rnvr", ".zst.rnvr"];

/// `videos/<camera>/<day>/<file><suffix>`.
pub fn video_path(camera: &str, day: &str, file: &str, enc: &Encoding) -> String {
    format!("videos/{camera}/{day}/{file}{}", enc.suffix())
}

/// `images/<kind>/<rel><suffix>`.
pub fn image_path(kind: &str, rel: &str, enc: &Encoding) -> String {
    format!("images/{kind}/{rel}{}", enc.suffix())
}

/// `events/<camera>/<day>.jsonl<suffix>`: the events of a day, one JSON
/// object per line.
pub fn events_path(camera: &str, day: &str, enc: &Encoding) -> String {
    format!("events/{camera}/{day}.jsonl{}", enc.suffix())
}

/// `config/rustnvr-config-<stamp>.rnvrbak` (already sealed by the
/// passphrase: never compressed nor encrypted again).
pub fn config_path(stamp: &str) -> String {
    format!("config/rustnvr-config-{stamp}.rnvrbak")
}

/// `db/rustnvr-db-<stamp>.sqlite<suffix>`.
pub fn database_path(stamp: &str, enc: &Encoding) -> String {
    format!("db/rustnvr-db-{stamp}.sqlite{}", enc.suffix())
}

/// `<origin>/<rel>`.
pub fn with_origin(origin: &str, rel: &str) -> String {
    format!("{origin}/{rel}")
}

/// `rel` of `<origin>/<rel>`.
pub fn without_origin<'a>(origin: &str, path: &'a str) -> Option<&'a str> {
    path.strip_prefix(origin)?.strip_prefix('/')
}

/// A file name without the suffix of its encoding.
pub fn strip_suffix(file: &str) -> &str {
    let mut f = file;
    for s in [".rnvr", ".zst"] {
        f = f.strip_suffix(s).unwrap_or(f);
    }
    f
}

/// Start (ms since the epoch, UTC) of a segment named
/// `YYYYMMDDTHHMMSS.mmmZ[-recoveredN].mp4`.
pub fn segment_start_ms(name: &str) -> Option<i64> {
    let stem = name.strip_suffix(".mp4")?;
    let (ts, rest) = stem.split_at_checked(20)?;
    if !(rest.is_empty() || rest.starts_with('-')) {
        return None;
    }
    let b = ts.as_bytes();
    if b[8] != b'T' || b[15] != b'.' || b[19] != b'Z' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| ts.get(r)?.parse::<i32>().ok();
    let dt = jiff::civil::DateTime::new(
        i16::try_from(num(0..4)?).ok()?,
        i8::try_from(num(4..6)?).ok()?,
        i8::try_from(num(6..8)?).ok()?,
        i8::try_from(num(9..11)?).ok()?,
        i8::try_from(num(11..13)?).ok()?,
        i8::try_from(num(13..15)?).ok()?,
        num(16..19)?.checked_mul(1_000_000)?,
    )
    .ok()?;
    Some(
        dt.to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .ok()?
            .timestamp()
            .as_millisecond(),
    )
}

/// `(camera, day, file, start_ms)` of `[<origin>/]videos/<camera>/<day>/<file>`,
/// `file` without the suffix of its encoding.
pub fn parse_video_path(path: &str) -> Option<(String, String, String, i64)> {
    let parts: Vec<&str> = path.split('/').collect();
    let n = parts.len();
    if n < 4 || parts[n - 4] != "videos" {
        return None;
    }
    let file = strip_suffix(parts[n - 1]);
    let start = segment_start_ms(file)?;
    Some((
        parts[n - 3].to_owned(),
        parts[n - 2].to_owned(),
        file.to_owned(),
        start,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Encoding, MasterKey};

    #[test]
    fn paths_roundtrip() {
        let enc = Encoding {
            compress: false,
            key: Some(MasterKey::generate().expect("key")),
        };
        let p = video_path("jardin", "2026-12-31", "20261231T101500.250Z.mp4", &enc);
        assert_eq!(p, "videos/jardin/2026-12-31/20261231T101500.250Z.mp4.rnvr");
        let (camera, day, file, start_ms) = parse_video_path(&p).expect("parse");
        assert_eq!((camera.as_str(), day.as_str()), ("jardin", "2026-12-31"));
        assert_eq!(file, "20261231T101500.250Z.mp4");
        assert_eq!(start_ms, 1_798_712_100_250);
        let plain = Encoding {
            compress: true,
            key: None,
        };
        let q = video_path(
            "a",
            "2026-01-02",
            "20260102T000000.000Z-recovered1.mp4",
            &plain,
        );
        assert!(parse_video_path(&q).is_some(), "{q}");
        assert!(parse_video_path("videos/a/2026-01-02/notes.txt").is_none());
        assert!(parse_video_path("images/thumbnails/a/1.jpg").is_none());
    }

    #[test]
    fn other_paths() {
        let enc = Encoding {
            compress: true,
            key: None,
        };
        assert_eq!(
            image_path("thumbnails", "jardin/12.jpg", &enc),
            "images/thumbnails/jardin/12.jpg.zst"
        );
        assert_eq!(
            config_path("20261231-101500"),
            "config/rustnvr-config-20261231-101500.rnvrbak"
        );
        assert_eq!(
            database_path("20261231-101500", &enc),
            "db/rustnvr-db-20261231-101500.sqlite.zst"
        );
        assert_eq!(with_origin("maison", "videos/x"), "maison/videos/x");
        assert_eq!(
            without_origin("maison", "maison/videos/x"),
            Some("videos/x")
        );
        assert_eq!(without_origin("maison", "autre/videos/x"), None);
    }
}
