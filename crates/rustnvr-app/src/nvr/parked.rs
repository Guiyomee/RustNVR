//! Vehicles parked in the picture of a camera (`ignore_parked`): a car
//! standing in the drive would otherwise be recognized in every motion, and
//! make each of them an event « Voiture ».
//!
//! RustNVR remembers, camera by camera, where it saw vehicles. A vehicle
//! seen at the same place (boxes overlapping by [`SAME_PLACE`], or, for the
//! same kind of vehicle, one box inside the other: [`INSIDE`]) in two
//! pictures some time apart
//! ([`STILL_AFTER_MS`]) is standing there; one found there again in a later
//! event is marked `parked`. A car passing in the street is never at the
//! same place twice, so the next one passing there still counts. A place is
//! forgotten when the vehicle is missing from the pictures analysed over
//! [`GONE_AFTER_MS`] (in daylight only: at night the recognition misses a
//! small car far away on every picture for hours), after
//! [`FORGET_AFTER_MS`] without seeing it, and when RustNVR restarts (kept in
//! memory only). A vehicle found on a closer look (zoomed picture) at a place
//! keeps it too.
//!
//! A motorised camera that turns does not forget its places: they are boxes in
//! the picture, so a vehicle is marked parked again only where a place overlaps
//! it ([`same_place`]). A camera back to the same framing (its rest position, a
//! preset) finds its parked car as before, instead of counting it as new at
//! every return; one looking elsewhere matches no box, and a place it does not
//! come back to see is forgotten after [`GONE_AFTER_MS`] like any other.

use rustnvr_core::{CameraId, DetectedObject};
use std::collections::HashMap;

/// Labels of the vehicles that can be parked.
const VEHICLES: &[&str] = &["car", "truck", "bus", "motorcycle", "bicycle"];
/// Overlap (intersection over union) of two boxes of the same vehicle: the
/// boxes move a little between pictures, more at night.
const SAME_PLACE: f32 = 0.6;
/// Share of a box inside the box of a place for the same vehicle too (same
/// kind): part of the car (seen on a closer look, or half hidden), or the
/// box of a small car far away, which jumps more than the overlap allows
/// (seen on 18/12: 0.45 for one car parked across the street).
const INSIDE: f32 = 0.8;
/// A box around the box of a place is the same vehicle only up to this many
/// times its area: a car passing in front of a small car parked far away
/// covers it whole, and must count (seen on 18/12: the box of the parked car
/// across the street grew 2.3 times; a car driving past it, 3.6 times).
const GROWN: f32 = 2.5;
/// A vehicle found at the same place this long after is standing there.
const STILL_AFTER_MS: i64 = 20_000;
/// The vehicle is missing from the pictures analysed over this long (and
/// from [`MISSES`] at least): it left. At night the recognition misses a
/// parked car for minutes at a time (up to 9 min, 22 pictures in a row, on
/// 18/12, the car still there), so a few pictures are not enough. Pictures
/// in night vision do not count at all: on 23/12 the small car across the
/// street was missed on every whole picture from 21:42 to 06:40 (about 400),
/// and found only on closer looks.
const GONE_AFTER_MS: i64 = 30 * 60 * 1000;
/// Fewest pictures in a row without the vehicle before it can be gone.
const MISSES: u8 = 2;
/// A place not seen again for this long is forgotten.
const FORGET_AFTER_MS: i64 = 24 * 3600 * 1000;
/// Places remembered for one camera.
const MAX_PLACES: usize = 32;

/// Where a vehicle was seen.
#[derive(Clone, Debug, PartialEq)]
struct Place {
    /// What it is (`car`…), and its box (picture fractions), as last seen.
    label: String,
    bbox: [f32; 4],
    /// The event where it was first seen there.
    event: i64,
    /// When it was first and last seen there (milliseconds).
    first_ms: i64,
    last_ms: i64,
    /// Pictures in a row without it, the first one when.
    misses: u8,
    missing_since: Option<i64>,
}

impl Place {
    /// Seen there in two pictures some time apart.
    fn still(&self) -> bool {
        self.last_ms - self.first_ms >= STILL_AFTER_MS
    }

    /// Missing from the pictures for long enough at `now_ms`: it left.
    fn gone(&self, now_ms: i64) -> bool {
        self.misses >= MISSES
            && self
                .missing_since
                .is_some_and(|t| now_ms - t >= GONE_AFTER_MS)
    }
}

/// The places of the vehicles of every camera.
#[derive(Default)]
pub(super) struct Parked(std::sync::Mutex<HashMap<CameraId, Vec<Place>>>);

impl Parked {
    /// Marks `parked` the vehicles of `objects` (found on a picture of
    /// `event` of `camera`) standing where a vehicle stood in an earlier
    /// event.
    pub(super) fn mark(&self, camera: &CameraId, event: i64, objects: &mut [DetectedObject]) {
        let all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(places) = all.get(camera) {
            mark(places, event, objects);
        }
    }

    /// Learns from the vehicles (`found`, on the whole picture of `event`
    /// analysed at `now_ms`, in night vision if `night`) where vehicles
    /// stand.
    pub(super) fn learn(
        &self,
        camera: &CameraId,
        event: i64,
        now_ms: i64,
        night: bool,
        found: &[Vehicle<'_>],
    ) {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let places = all.entry(camera.clone()).or_default();
        learn(places, event, now_ms, night, found);
        if places.is_empty() {
            all.remove(camera);
        }
    }

    /// Vehicles `found` on a closer look (zoomed picture, boxes in fractions
    /// of the whole picture) at `now_ms`: those at a known place keep it.
    /// Nothing else changes: the closer look shows a part of the picture
    /// only.
    pub(super) fn seen_closer(&self, camera: &CameraId, now_ms: i64, found: &[Vehicle<'_>]) {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(places) = all.get_mut(camera) {
            seen_closer(places, now_ms, found);
        }
    }
}

/// Whether `label` is a vehicle that can be parked.
fn vehicle(label: &str) -> bool {
    VEHICLES.contains(&label)
}

/// A vehicle on a picture: what it is, and its box.
pub(super) type Vehicle<'a> = (&'a str, [f32; 4]);

/// The vehicles found by the recognition in `found`.
pub(super) fn vehicles(found: &[DetectedObject]) -> Vec<Vehicle<'_>> {
    found
        .iter()
        .filter(|o| !o.by_camera && vehicle(&o.label))
        .filter_map(|o| o.bbox.map(|b| (o.label.as_str(), b)))
        .collect()
}

/// Area of a box.
fn area(r: [f32; 4]) -> f32 {
    (r[2] - r[0]).max(0.0) * (r[3] - r[1]).max(0.0)
}

/// Area common to two boxes.
fn common(a: [f32; 4], b: [f32; 4]) -> f32 {
    let w = (a[2].min(b[2]) - a[0].max(b[0])).max(0.0);
    let h = (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
    w * h
}

/// Intersection over union of two boxes.
fn overlap(a: [f32; 4], b: [f32; 4]) -> f32 {
    let both = common(a, b);
    let union = area(a) + area(b) - both;
    if union <= 0.0 { 0.0 } else { both / union }
}

/// Whether a `label` seen at `bbox` is the vehicle of place `p`: boxes
/// overlapping enough (the recognition may call it a car, then a truck); or
/// the same kind, with the box inside the place's (part of it) or around it
/// and not much larger (the box of a small car far away jumps).
fn same_place(p: &Place, label: &str, bbox: [f32; 4]) -> bool {
    if overlap(p.bbox, bbox) >= SAME_PLACE {
        return true;
    }
    let both = common(p.bbox, bbox);
    let (place, seen) = (area(p.bbox), area(bbox));
    p.label == label
        && both > 0.0
        && (both >= INSIDE * seen || (both >= INSIDE * place && seen <= GROWN * place))
}

/// See [`Parked::mark`].
fn mark(places: &[Place], event: i64, objects: &mut [DetectedObject]) {
    for o in objects.iter_mut() {
        if o.by_camera || !vehicle(&o.label) {
            continue;
        }
        let Some(bbox) = o.bbox else { continue };
        o.parked = places
            .iter()
            .any(|p| p.event != event && p.still() && same_place(p, &o.label, bbox));
    }
}

/// The place of `places` where a `label` seen at `bbox` stands, the one it
/// overlaps most.
fn best_place(places: &[Place], label: &str, bbox: [f32; 4]) -> Option<(usize, f32)> {
    places
        .iter()
        .enumerate()
        .filter(|(_, p)| same_place(p, label, bbox))
        .map(|(i, p)| (i, overlap(p.bbox, bbox)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
}

/// See [`Parked::seen_closer`].
fn seen_closer(places: &mut [Place], now_ms: i64, found: &[Vehicle<'_>]) {
    for &(label, bbox) in found {
        if let Some((i, _)) = best_place(places, label, bbox) {
            let p = &mut places[i];
            p.last_ms = p.last_ms.max(now_ms);
            p.misses = 0;
            p.missing_since = None;
        }
    }
}

/// See [`Parked::learn`].
fn learn(places: &mut Vec<Place>, event: i64, now_ms: i64, night: bool, found: &[Vehicle<'_>]) {
    places.retain(|p| now_ms - p.last_ms < FORGET_AFTER_MS);
    let mut seen = vec![false; places.len()];
    for &(label, bbox) in found {
        match best_place(places, label, bbox) {
            Some((i, o)) => {
                let p = &mut places[i];
                // Part of it only (half hidden): the place keeps its box.
                if o >= SAME_PLACE {
                    p.bbox = bbox;
                    label.clone_into(&mut p.label);
                }
                p.last_ms = now_ms;
                p.misses = 0;
                p.missing_since = None;
                seen[i] = true;
            }
            None => {
                places.push(Place {
                    label: label.to_owned(),
                    bbox,
                    event,
                    first_ms: now_ms,
                    last_ms: now_ms,
                    misses: 0,
                    missing_since: None,
                });
                seen.push(true);
            }
        }
    }
    // Missing from this picture: gone once missing from the pictures for
    // long enough (the recognition misses a car for minutes, at night). In
    // night vision a miss proves nothing: it does not count.
    for (p, seen) in places.iter_mut().zip(&seen) {
        if !seen && !night {
            p.misses = p.misses.saturating_add(1);
            p.missing_since.get_or_insert(now_ms);
        }
    }
    places.retain(|p| !p.gone(now_ms));
    if places.len() > MAX_PLACES {
        places.sort_by_key(|p| std::cmp::Reverse(p.last_ms));
        places.truncate(MAX_PLACES);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cars at these boxes, as `learn` takes them.
    fn cars(boxes: &[[f32; 4]]) -> Vec<Vehicle<'static>> {
        boxes.iter().map(|&b| ("car", b)).collect()
    }

    fn car(bbox: [f32; 4]) -> DetectedObject {
        DetectedObject {
            label: "car".into(),
            score: 0.9,
            bbox: Some(bbox),
            zone: None,
            plate: None,
            plate_owner: None,
            by_camera: false,
            parked: false,
        }
    }

    #[test]
    fn a_car_standing_there_is_parked_in_the_next_events() {
        let drive = [0.6, 0.5, 0.9, 0.8];
        let mut places = Vec::new();
        // Event 1: the car arrives, then stands (a picture 30 s later).
        let mut seen = vec![car(drive)];
        mark(&places, 1, &mut seen);
        assert!(!seen[0].parked, "the car arriving counts");
        learn(&mut places, 1, 0, false, &cars(&[drive]));
        learn(
            &mut places,
            1,
            30_000,
            false,
            &cars(&[[0.61, 0.5, 0.9, 0.81]]),
        );
        // Still in event 1: the same car, not parked.
        let mut again = vec![car(drive)];
        mark(&places, 1, &mut again);
        assert!(!again[0].parked);
        // Event 2, an hour later: the car is parked, the cat counts.
        let mut later = vec![car([0.6, 0.52, 0.89, 0.8]), car([0.1, 0.1, 0.2, 0.2])];
        later[1].label = "cat".into();
        mark(&places, 2, &mut later);
        assert!(later[0].parked);
        assert!(!later[1].parked && later[1].counts());
        // A truck at the same place too (the recognition hesitates).
        let mut truck = vec![car(drive)];
        truck[0].label = "truck".into();
        mark(&places, 3, &mut truck);
        assert!(truck[0].parked);
        // A car elsewhere counts.
        let mut other = vec![car([0.0, 0.5, 0.3, 0.8])];
        mark(&places, 3, &mut other);
        assert!(!other[0].parked);
    }

    #[test]
    fn a_turning_camera_back_to_its_framing_keeps_the_parked_car() {
        // A motorised camera (gogui63): a car stands in the drive, the camera
        // follows a cat elsewhere (no car on those pictures), then comes back
        // to the same framing. The car must still be parked, not counted as a
        // new one. Turning no longer forgets the places.
        let drive = [0.6, 0.5, 0.9, 0.8];
        let mut places = Vec::new();
        learn(&mut places, 1, 0, false, &cars(&[drive]));
        learn(&mut places, 1, 30_000, false, &cars(&[drive]));
        // The camera turns away: a few pictures of another framing, no car
        // (well under GONE_AFTER_MS).
        for i in 1..=4 {
            learn(&mut places, 2, 30_000 + i * 2_000, false, &cars(&[]));
        }
        // Back to the drive: the parked car is recognized, not a new event.
        let mut back = vec![car([0.61, 0.51, 0.9, 0.8])];
        mark(&places, 3, &mut back);
        assert!(
            back[0].parked,
            "still the parked car after the camera turned"
        );
        // A place the camera never comes back to see still leaves on its own.
        learn(&mut places, 4, 30_000 + GONE_AFTER_MS, false, &cars(&[]));
        learn(&mut places, 4, 60_000 + GONE_AFTER_MS, false, &cars(&[]));
        assert!(places.is_empty());
    }

    #[test]
    fn cars_passing_at_the_same_place_are_never_parked() {
        let lane = [0.1, 0.3, 0.3, 0.45];
        let mut places = Vec::new();
        // A car in the street, in one picture only (it drives on).
        learn(&mut places, 1, 0, false, &cars(&[lane]));
        learn(
            &mut places,
            1,
            3_000,
            false,
            &cars(&[[0.4, 0.3, 0.6, 0.45]]),
        );
        // Another one an hour later at the same place: it counts.
        let mut next = vec![car(lane)];
        mark(&places, 2, &mut next);
        assert!(!next[0].parked);
    }

    #[test]
    fn a_car_that_left_is_forgotten() {
        let drive = [0.6, 0.5, 0.9, 0.8];
        let mut places = Vec::new();
        learn(&mut places, 1, 0, false, &cars(&[drive]));
        learn(&mut places, 1, 30_000, false, &cars(&[drive]));
        // Missed (at night): still remembered.
        learn(&mut places, 2, 60_000, false, &cars(&[]));
        learn(&mut places, 2, 90_000, false, &cars(&[]));
        let mut back = vec![car(drive)];
        mark(&places, 3, &mut back);
        assert!(back[0].parked);
        // Missing from the pictures for half an hour: it left.
        learn(
            &mut places,
            3,
            60_000 + GONE_AFTER_MS - 1,
            false,
            &cars(&[]),
        );
        assert_eq!(places.len(), 1);
        learn(&mut places, 3, 60_000 + GONE_AFTER_MS, false, &cars(&[]));
        assert!(places.is_empty());
        // Missing from one picture only, even long after: not gone yet (no
        // picture was analysed meanwhile, it may stand there still).
        learn(&mut places, 4, 0, false, &cars(&[drive]));
        learn(&mut places, 4, 30_000, false, &cars(&[drive]));
        learn(&mut places, 5, 3_600_000, false, &cars(&[]));
        assert_eq!(places.len(), 1);
        // Not seen for a day: forgotten.
        learn(&mut places, 6, 30_000 + FORGET_AFTER_MS, false, &cars(&[]));
        assert!(places.is_empty());
    }

    #[test]
    fn a_car_missed_for_minutes_at_night_stays_parked() {
        // Seen on 18/12: the car of the drive, missed by the recognition
        // on 22 pictures in a row over 9 minutes, then found again.
        let drive = [0.77, 0.54, 1.0, 0.75];
        let mut places = Vec::new();
        learn(&mut places, 1, 0, false, &cars(&[drive]));
        learn(
            &mut places,
            1,
            30_000,
            false,
            &cars(&[[0.73, 0.54, 1.0, 0.75]]),
        );
        for i in 0..22 {
            learn(&mut places, 2, 60_000 + i * 25_000, false, &cars(&[]));
        }
        let mut back = vec![car([0.76, 0.54, 1.0, 0.74])];
        mark(&places, 2, &mut back);
        assert!(back[0].parked, "still the parked car");
        learn(
            &mut places,
            2,
            620_000,
            false,
            &cars(&[[0.76, 0.54, 1.0, 0.74]]),
        );
        assert_eq!(places.len(), 1);
    }

    #[test]
    fn a_car_missed_all_night_stays_parked() {
        // Seen on 23/12: the small car across the street, found on the
        // whole picture in the evening, missed on every whole picture in
        // night vision from 21:42 to 06:40, found on closer looks only.
        let far = [0.662, 0.514, 0.76, 0.574];
        let min = 60_000;
        let mut places = Vec::new();
        learn(&mut places, 1, 0, true, &cars(&[far]));
        learn(&mut places, 1, 30_000, true, &cars(&[far]));
        // Hours of whole pictures without it, at night: not gone.
        for i in 1..=60 {
            learn(&mut places, 2 + i, i * 10 * min, true, &cars(&[]));
        }
        assert_eq!(places.len(), 1);
        // A closer look finds it: parked, and the place is kept.
        let closer = [0.6615, 0.515, 0.7605, 0.572];
        let mut seen = vec![car(closer)];
        mark(&places, 70, &mut seen);
        assert!(seen[0].parked, "the car across the street, parked");
        seen_closer(&mut places, 601 * min, &cars(&[closer]));
        assert_eq!(places[0].last_ms, 601 * min);
        assert_eq!(places[0].misses, 0);
        // A closer look elsewhere neither adds a place nor removes one.
        seen_closer(&mut places, 602 * min, &cars(&[[0.1, 0.6, 0.3, 0.8]]));
        assert_eq!(places.len(), 1);
        // In daylight, missing for half an hour: it left.
        learn(&mut places, 71, 700 * min, false, &cars(&[]));
        learn(&mut places, 72, 730 * min, false, &cars(&[]));
        assert!(places.is_empty());
    }

    #[test]
    fn part_of_a_parked_car_is_parked() {
        let drive = [0.77, 0.55, 1.0, 0.75];
        let far = [0.67, 0.51, 0.77, 0.57];
        let mut places = Vec::new();
        learn(&mut places, 1, 0, false, &cars(&[drive, far]));
        // The small car across the street: its box jumps (overlap 0.45).
        learn(
            &mut places,
            1,
            30_000,
            false,
            &cars(&[drive, [0.71, 0.52, 0.77, 0.58]]),
        );
        assert_eq!(places.len(), 2);
        // Seen on a closer look: the lower part of the car only.
        let mut seen = vec![car([0.77, 0.6, 0.84, 0.74]), car([0.71, 0.52, 0.77, 0.58])];
        mark(&places, 2, &mut seen);
        assert!(seen.iter().all(|o| o.parked));
        // Part of it (half hidden) keeps the box of the place.
        learn(
            &mut places,
            2,
            60_000,
            false,
            &cars(&[[0.77, 0.6, 0.84, 0.74], far]),
        );
        assert_eq!(places.len(), 2);
        assert_eq!(places[0].bbox, drive);
        // A car passing in front of it, larger than it and beside it,
        // counts.
        let mut passing = vec![car([0.55, 0.5, 0.85, 0.7])];
        mark(&places, 3, &mut passing);
        assert!(!passing[0].parked);
    }

    #[test]
    fn boxes_overlap() {
        assert!((overlap([0.0, 0.0, 1.0, 1.0], [0.0, 0.0, 1.0, 1.0]) - 1.0).abs() < 1e-6);
        assert_eq!(overlap([0.0, 0.0, 0.1, 0.1], [0.5, 0.5, 0.6, 0.6]), 0.0);
        let half = overlap([0.0, 0.0, 0.2, 0.1], [0.1, 0.0, 0.3, 0.1]);
        assert!((half - 1.0 / 3.0).abs() < 1e-6);
    }
}
