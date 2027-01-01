//! What a pass may delete from a backup: never because a disk is missing,
//! never a large part of it at once without a confirmation.

use super::paths::{parse_video_path, without_origin};
use std::collections::{BTreeMap, HashMap};

/// Files of a group (a camera, a kind of pictures…) on the backup.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GroupCount {
    /// On the backup.
    pub remote: u64,
    /// Sent in the last seven days: the normal flow, that the retention
    /// deletes as much of.
    pub recent: u64,
    /// Deletions waiting in the group (all of them, not one batch).
    pub pending: u64,
}

/// Days of sends counted as the normal flow.
pub const RECENT_DAYS: i64 = 7;

/// The group of a path: `<origin>/videos/<camera>/`, `<origin>/images/<kind>/`,
/// `<origin>/<folder>/`, or the first folder outside the origin.
pub fn group_of(origin: &str, path: &str) -> Option<String> {
    let Some(rel) = without_origin(origin, path) else {
        let (first, _) = path.split_once('/')?;
        return Some(format!("{first}/"));
    };
    let parts: Vec<&str> = rel.split('/').collect();
    match parts.as_slice() {
        ["videos", cam, _, ..] | ["images", cam, _, ..] => {
            Some(format!("{origin}/{}/{cam}/", parts[0]))
        }
        [first, _, ..] => Some(format!("{origin}/{first}/")),
        _ => None,
    }
}

/// The deletions of `pending` that may be made now.
///
/// - `follow`: they come from the retention of the server; those of a
///   camera whose source is not `healthy` (missing, not mounted, empty)
///   wait — a dead or unmounted disk never empties a backup.
/// - In a group, more deletions waiting (all of them, not only this batch)
///   than the tenth of its files or than two days of what is sent to it is
///   refused (`Err`, French, for the interface) unless `confirmed`: a
///   retention lowered by mistake, a clock gone wrong.
pub fn allowed_deletes(
    origin: &str,
    pending: &[String],
    counts: &HashMap<String, GroupCount>,
    healthy: &HashMap<String, bool>,
    follow: bool,
    confirmed: bool,
) -> Result<Vec<String>, String> {
    let kept: Vec<String> = pending
        .iter()
        .filter(|p| {
            !follow
                || parse_video_path(p)
                    .is_none_or(|(camera, ..)| healthy.get(&camera).copied().unwrap_or(false))
        })
        .cloned()
        .collect();
    if confirmed {
        return Ok(kept);
    }
    let mut per_group: BTreeMap<String, u64> = BTreeMap::new();
    for p in &kept {
        if let Some(g) = group_of(origin, p) {
            *per_group.entry(g).or_default() += 1;
        }
    }
    let mut blocked = Vec::new();
    for (group, n) in per_group {
        let c = counts.get(&group).copied().unwrap_or_default();
        let n = n.max(c.pending);
        let limit = c
            .remote
            .div_ceil(10)
            .max(c.recent * 2 / RECENT_DAYS.unsigned_abs());
        if n > limit {
            let label = group
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or(&group)
                .to_owned();
            blocked.push(format!("{n} fichiers sur {} de « {label} »", c.remote));
        }
    }
    if blocked.is_empty() {
        Ok(kept)
    } else {
        Err(format!(
            "suppression massive bloquée : {} ; confirmez-la si elle est voulue",
            blocked.join(", ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(cam: &str, n: u32) -> String {
        format!("maison/videos/{cam}/2026-12-01/20261201T0000{n:02}.000Z.mp4")
    }

    fn counts(cam: &str, remote: u64, recent: u64) -> HashMap<String, GroupCount> {
        HashMap::from([(
            format!("maison/videos/{cam}/"),
            GroupCount {
                remote,
                recent,
                pending: 0,
            },
        )])
    }

    #[test]
    fn small_deletes_pass() {
        let pending = vec![v("a", 1)];
        let ok = allowed_deletes(
            "maison",
            &pending,
            &counts("a", 100, 0),
            &HashMap::from([("a".to_owned(), true)]),
            true,
            false,
        );
        assert_eq!(ok, Ok(pending));
    }

    #[test]
    fn unhealthy_source_blocks_follow_deletes() {
        let pending = vec![v("a", 1)];
        let sick = HashMap::from([("a".to_owned(), false)]);
        assert_eq!(
            allowed_deletes("maison", &pending, &counts("a", 100, 0), &sick, true, true),
            Ok(vec![])
        );
        // A camera with no source at all (removed): same.
        assert_eq!(
            allowed_deletes(
                "maison",
                &pending,
                &counts("a", 100, 0),
                &HashMap::new(),
                true,
                true
            ),
            Ok(vec![])
        );
        // Age or size deletions of the backup itself do not look at the source.
        assert_eq!(
            allowed_deletes(
                "maison",
                &pending,
                &counts("a", 100, 0),
                &sick,
                false,
                false
            ),
            Ok(pending)
        );
    }

    #[test]
    fn mass_delete_is_blocked_unless_confirmed() {
        let pending: Vec<String> = (0..5).map(|n| v("a", n)).collect();
        let healthy = HashMap::from([("a".to_owned(), true)]);
        let blocked = allowed_deletes(
            "maison",
            &pending,
            &counts("a", 20, 0),
            &healthy,
            true,
            false,
        );
        assert!(
            matches!(blocked, Err(ref m) if m.contains('a')),
            "{blocked:?}"
        );
        // As many as were sent last week: the normal flow.
        assert_eq!(
            allowed_deletes(
                "maison",
                &pending,
                &counts("a", 20, 18),
                &healthy,
                true,
                false
            ),
            Ok(pending.clone())
        );
        assert_eq!(
            allowed_deletes(
                "maison",
                &pending,
                &counts("a", 20, 0),
                &healthy,
                true,
                true
            ),
            Ok(pending)
        );
    }

    #[test]
    fn the_whole_wave_counts_not_the_batch() {
        let batch: Vec<String> = (0..3).map(|n| v("a", n)).collect();
        let healthy = HashMap::from([("a".to_owned(), true)]);
        let mut c = counts("a", 40, 0);
        assert!(allowed_deletes("maison", &batch, &c, &healthy, true, false).is_ok());
        c.get_mut("maison/videos/a/").expect("group").pending = 9;
        assert!(allowed_deletes("maison", &batch, &c, &healthy, true, false).is_err());
    }

    #[test]
    fn other_groups_use_the_count_rule() {
        let pending: Vec<String> = (0..3)
            .map(|n| format!("maison/images/thumbnails/a/{n}.jpg"))
            .collect();
        let c = HashMap::from([(
            "maison/images/thumbnails/".to_owned(),
            GroupCount {
                remote: 10,
                recent: 0,
                pending: 0,
            },
        )]);
        assert!(allowed_deletes("maison", &pending, &c, &HashMap::new(), true, false).is_err());
        let c = HashMap::from([(
            "maison/images/thumbnails/".to_owned(),
            GroupCount {
                remote: 100,
                recent: 0,
                pending: 0,
            },
        )]);
        assert_eq!(
            allowed_deletes("maison", &pending, &c, &HashMap::new(), true, false),
            Ok(pending)
        );
    }

    #[test]
    fn group_of_paths() {
        assert_eq!(
            group_of("maison", &v("a", 1)).as_deref(),
            Some("maison/videos/a/")
        );
        assert_eq!(
            group_of("maison", "maison/images/timelapses/a/x.mp4").as_deref(),
            Some("maison/images/timelapses/")
        );
        assert_eq!(
            group_of("maison", "maison/config/x.rnvrbak").as_deref(),
            Some("maison/config/")
        );
        assert_eq!(
            group_of("maison", ".rustnvr-backups/x.rnvrbak").as_deref(),
            Some(".rustnvr-backups/")
        );
    }
}
