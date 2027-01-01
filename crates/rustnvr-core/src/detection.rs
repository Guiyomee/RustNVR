//! Motion detection settings of a camera and detection events.

use crate::camera::CameraId;
use serde::{Deserialize, Serialize};

/// Most zones per camera.
pub const MAX_ZONES: usize = 8;
/// Most points per zone.
pub const MAX_ZONE_POINTS: usize = 32;
/// Most privacy masks per camera.
pub const MAX_MASKS: usize = 8;
/// Most detections of the camera itself (ONVIF topics) used per camera.
pub const MAX_ONVIF_DETECTIONS: usize = 32;

/// A rectangle of the picture hidden from view (privacy): blacked out in
/// the live view, playback, thumbnails, snapshots and exports, and ignored by
/// motion detection. Recordings keep the full picture (no re-encoding).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrivacyMask {
    /// Name shown in the interface.
    pub name: String,
    /// `[x1, y1, x2, y2]` in fractions of the picture: the mask, or the box
    /// around its polygon.
    pub rect: [f32; 4],
    /// Corners of a polygonal mask (3 to [`MAX_MASK_POINTS`]), fractions of
    /// the picture; empty: the rectangle.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<[f32; 2]>,
}

/// Most corners of a polygonal privacy mask.
pub const MAX_MASK_POINTS: usize = 32;

/// Height of the bands a polygonal mask is blacked out with (fraction of
/// the picture: 1/90, 12 lines of a 1080p picture).
const MASK_BAND: f32 = 1.0 / 90.0;

impl PrivacyMask {
    /// Whether `(x, y)` (picture fractions) is hidden by this mask.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        if self.points.len() >= 3 {
            polygon_contains(&self.points, x, y)
        } else {
            let [x1, y1, x2, y2] = self.rect;
            x >= x1 && x <= x2 && y >= y1 && y <= y2
        }
    }

    /// Rectangles covering the mask, for FFmpeg (which only blacks out
    /// rectangles) and the players: the rectangle itself, or for a polygon
    /// horizontal bands, each as wide as the polygon within it (never less
    /// than the polygon: nothing hidden shows), the same bands next to each
    /// other merged.
    pub fn rects(&self) -> Vec<[f32; 4]> {
        if self.points.len() < 3 {
            return vec![self.rect];
        }
        let clamp = |v: f32| v.clamp(0.0, 1.0);
        let top = self.points.iter().map(|p| clamp(p[1])).fold(1.0, f32::min);
        let bottom = self.points.iter().map(|p| clamp(p[1])).fold(0.0, f32::max);
        let mut out: Vec<[f32; 4]> = Vec::new();
        let mut y0 = top;
        while y0 < bottom {
            let y1 = (y0 + MASK_BAND).min(bottom);
            if let Some((x0, x1)) = band_extent(&self.points, y0, y1) {
                let band = [clamp(x0), y0, clamp(x1), y1];
                match out.last_mut() {
                    Some(last) if last[0] == band[0] && last[2] == band[2] && last[3] >= y0 => {
                        last[3] = y1;
                    }
                    _ => out.push(band),
                }
            }
            y0 = y1;
        }
        out
    }
}

/// Whether `(x, y)` is inside the polygon `poly` (even-odd rule).
fn polygon_contains(poly: &[[f32; 2]], x: f32, y: f32) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let ([xi, yi], [xj, yj]) = (poly[i], poly[j]);
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Leftmost and rightmost points of the polygon `poly` between the lines
/// `y0` and `y1`: among its corners in the band and where its sides cross
/// the two lines.
fn band_extent(poly: &[[f32; 2]], y0: f32, y1: f32) -> Option<(f32, f32)> {
    let mut xs: Vec<f32> = poly
        .iter()
        .filter(|p| p[1] >= y0 && p[1] <= y1)
        .map(|p| p[0])
        .collect();
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        for y in [y0, y1] {
            if (a[1] - y) * (b[1] - y) < 0.0 {
                xs.push(a[0] + (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]));
            }
        }
    }
    let min = xs.iter().copied().fold(f32::INFINITY, f32::min);
    let max = xs.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    (min <= max).then_some((min, max))
}

/// Motion detection settings of one camera, edited in the web interface.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MotionSettings {
    /// Analyse this camera. Off by default: decoding costs CPU.
    pub enabled: bool,
    /// 1 (only large, contrasted changes) to 100 (the slightest change),
    /// used for the whole picture when there is no zone.
    pub sensitivity: u8,
    /// Areas where motion counts. Empty: the whole picture.
    #[serde(default)]
    pub zones: Vec<MotionZone>,
    /// Objects to recognize for this camera (optional AI), among the labels
    /// of `[ai]`; empty: all of them.
    #[serde(default)]
    pub objects: Vec<String>,
    /// Areas hidden from view (privacy masks).
    #[serde(default)]
    pub masks: Vec<PrivacyMask>,
    /// Lines whose crossings are counted.
    #[serde(default)]
    pub lines: Vec<CrossingLine>,
    /// When motion and crossings count (and motion-gated recording
    /// records); empty: all the time.
    #[serde(default)]
    pub schedule: Vec<crate::schedule::TimeRange>,
    /// No notification (webhooks: motion, objects, crossings) for this
    /// camera; events, recording and MQTT go on, and failure notifications
    /// (camera offline, storage, recording) still go through. Written only
    /// when set, so that an older version still reads the settings.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mute_notifications: bool,
    /// A short video of each day (one picture a minute) is made every
    /// night from the recordings. Written only when set.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub timelapse: bool,
    /// Time-lapses of its own ([`crate::timelapse`]): intervals, same time
    /// each day, only the action, by day, week, month or year. Written only
    /// when there are some.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub timelapses: Vec<crate::timelapse::TimelapseRule>,
    /// The picture of an event (thumbnail, object recognition, notifications)
    /// is the photo the camera gives through ONVIF (`GetSnapshotUri`, full
    /// definition) instead of a picture of the detection stream; that one
    /// when the photo fails. Needs the camera's ONVIF port. Written only
    /// when set.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub camera_photo: bool,
    /// Widest camera photo kept, in pixels: one of [`CAMERA_PHOTO_WIDTHS`],
    /// 0 for the camera's own size. Written only when not the default.
    #[serde(
        default = "default_camera_photo_width",
        skip_serializing_if = "is_default_camera_photo_width"
    )]
    pub camera_photo_width: u32,
    /// Do not report a frozen or covered picture for this camera (a camera
    /// filming a dark room whose light is switched off at night, for
    /// example). Written only when set.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_picture_check: bool,
    /// Motion counts only in patches of touching changed pixels large
    /// enough (about 0.1 % of the picture): scattered specks (raindrops,
    /// snowflakes, insects lit by the infrared, leaves) are left out.
    /// Written only when set.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ignore_specks: bool,
    /// With the object recognition running, motion in which it recognizes
    /// nothing makes no event: no notification, nothing in the events, and
    /// the event is removed when it ends (recording still starts at once).
    /// Written only when set.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub objects_required: bool,
    /// With `objects_required`, on a camera recording only on motion: the
    /// recordings of motion in which nothing was recognized are deleted
    /// too, once written (those shared with another event, or in a
    /// protected period, stay). Written only when set.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub drop_video_without_objects: bool,
    /// Detections of the camera itself that make events: topics of its
    /// ONVIF events, without prefixes
    /// (`RuleEngine/MyRuleDetector/PeopleDetect`). Used whether the
    /// detection of RustNVR (`enabled`) is on or not. Written only when
    /// there are some.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub onvif_detections: Vec<String>,
    /// What opens the events of this camera while `enabled`: RustNVR's own
    /// motion detection, the detections of the camera
    /// (`onvif_detections`), or both. The other one stays set but unused.
    /// Written only when not the default.
    #[serde(default, skip_serializing_if = "DetectedBy::is_default")]
    pub detected_by: DetectedBy,
    /// No object recognition (AI) on the pictures of this camera: only the
    /// objects the camera reports itself count. Written only when set.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_ai: bool,
    /// The counts of recognized objects sent to Home Assistant (MQTT, by
    /// object and by zone) keep their last value when the motion ends
    /// instead of going back to 0 (a parked car stays counted); they change
    /// with the next picture in which objects are recognized. Written only
    /// when set.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_counts: bool,
    /// A small person recognized on a picture (far from the camera) is
    /// looked at again on a square of the main stream around it, and kept
    /// only if the recognition finds a person there too: a post or a dark
    /// shape taken for someone far away rarely passes a closer look. One
    /// more analysis per small person. Written only when set.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub confirm_people: bool,
    /// A vehicle recognized at the same place as in an earlier event (a car
    /// parked in the picture) is marked « parked »: shown in the event, but
    /// it neither keeps a motion as an event nor turns on the sensors and
    /// webhooks, and the recognition goes on looking for something else.
    /// Written only when set.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ignore_parked: bool,
    /// The motion seen by RustNVR counts while the camera turns (ONVIF PTZ)
    /// and in the seconds after. By default it does not: the whole picture
    /// changes when a motorised camera turns. Written only when set.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub motion_while_turning: bool,
    /// The best picture of an event (the first one where objects are
    /// recognized) is sent to the vision language model of `[ai.vision]`:
    /// a sentence describing it is stored with the event. Written only
    /// when set.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub vision: bool,
    /// Objects that send the picture to the vision model (`person`, `car`…);
    /// empty: any object recognized. Written only when not empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vision_objects: Vec<String>,
    /// Second opinion: a person recognized but not seen by the vision model
    /// is left out (the event is not announced for it). The person sensor
    /// then waits for the answer of the model. Written only when set.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub vision_check: bool,
}

/// What opens the events of a camera ([`MotionSettings::detected_by`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectedBy {
    /// RustNVR's own motion detection on the picture.
    #[default]
    Rustnvr,
    /// The detections of the camera itself (ONVIF events).
    Camera,
    /// Either: the first one opens the event, the other one joins it.
    Both,
}

impl DetectedBy {
    #[allow(clippy::trivially_copy_pass_by_ref)]
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Widths offered for the camera photo (0: the camera's own size).
pub const CAMERA_PHOTO_WIDTHS: [u32; 3] = [1280, 1920, 0];

fn default_camera_photo_width() -> u32 {
    1920
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_default_camera_photo_width(w: &u32) -> bool {
    *w == default_camera_photo_width()
}

/// Most crossing lines per camera.
pub const MAX_LINES: usize = 4;

/// Which crossings of a line count.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrossingDirection {
    /// Both ways.
    #[default]
    Both,
    /// From the left of `a → b` to its right (the arrow of the interface).
    Forward,
    /// The other way.
    Backward,
}

/// A line of the picture whose crossings are counted (from one picture to
/// the next, the centre of what moves passes over it).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrossingLine {
    /// Name shown in the interface and in MQTT.
    pub name: String,
    /// First end, in fractions of the picture.
    pub a: [f32; 2],
    /// Second end.
    pub b: [f32; 2],
    /// Crossings counted.
    #[serde(default)]
    pub direction: CrossingDirection,
    /// Recognized objects (optional AI) one of which must be seen at the
    /// line for a crossing to count, e.g. `["person"]`; empty: any motion.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub objects: Vec<String>,
    /// Count who is inside: crossings in the arrow direction enter, the
    /// others leave (needs both directions counted).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub presence: bool,
}

impl Default for MotionSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            sensitivity: 50,
            zones: Vec::new(),
            objects: Vec::new(),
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
            detected_by: DetectedBy::Rustnvr,
            no_ai: false,
            keep_counts: false,
            confirm_people: false,
            ignore_parked: false,
            motion_while_turning: false,
            vision: false,
            vision_objects: Vec::new(),
            vision_check: false,
        }
    }
}

/// A polygonal area of the picture.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MotionZone {
    /// Display name, reported in events.
    pub name: String,
    /// Polygon corners, as fractions of the picture width and height (0..1),
    /// so that zones survive resolution changes.
    pub points: Vec<[f32; 2]>,
    /// Sensitivity in this zone, like [`MotionSettings::sensitivity`].
    pub sensitivity: u8,
    /// Recognized objects (optional AI) that count only inside this zone or
    /// the other zones listing them, e.g. `["person"]` for a path.
    #[serde(default)]
    pub objects: Vec<String>,
}

impl MotionZone {
    /// Whether the point `(x, y)` (fractions of the picture) is inside the
    /// zone (even-odd rule).
    pub fn contains(&self, x: f32, y: f32) -> bool {
        polygon_contains(&self.points, x, y)
    }
}

impl MotionSettings {
    /// Whether RustNVR analyses the picture of this camera (its own motion
    /// detection): on, and chosen in [`Self::detected_by`].
    pub fn motion_analysed(&self) -> bool {
        self.enabled && self.detected_by != DetectedBy::Camera
    }

    /// The detections of the camera that open events now: those ticked, when
    /// the detection is on and the camera is chosen in
    /// [`Self::detected_by`]; empty otherwise.
    pub fn camera_detections(&self) -> &[String] {
        if self.enabled && self.detected_by != DetectedBy::Rustnvr {
            &self.onvif_detections
        } else {
            &[]
        }
    }

    /// The counts of recognized objects this camera offers (Home Assistant):
    /// one per object to recognize (no zone), then one per zone and object
    /// that [`Self::locate`] can place in it. None when it recognizes no
    /// object ([`Self::no_ai`]) or looks for all of them ([`Self::objects`]
    /// empty: eighty counts).
    pub fn counters(&self) -> Vec<(Option<String>, String)> {
        if self.no_ai {
            return Vec::new();
        }
        let mut out: Vec<(Option<String>, String)> =
            self.objects.iter().map(|l| (None, l.clone())).collect();
        for zone in &self.zones {
            for label in &self.objects {
                let restricted = self.zones.iter().any(|z| z.objects.contains(label));
                if !restricted || zone.objects.contains(label) {
                    out.push((Some(zone.name.clone()), label.clone()));
                }
            }
        }
        out
    }

    /// Whether a recognized object counts for this camera, with the zone it
    /// is in: `None` when it does not count. An object is placed at the
    /// bottom middle of its box (where a person stands). Without zones it
    /// counts anywhere. With zones it counts only inside one of them: one of
    /// the zones listing its label when some do, any zone otherwise; an
    /// object without a box cannot be placed and does not count then. Labels
    /// not in [`Self::objects`] (when not empty) never count.
    pub fn locate(&self, o: &DetectedObject) -> Option<Option<String>> {
        if !self.objects.is_empty() && !self.objects.contains(&o.label) {
            return None;
        }
        if self.zones.is_empty() {
            return Some(None);
        }
        let (x, y) = o.bbox.map(|b| ((b[0] + b[2]) / 2.0, b[3]))?;
        let restricted = self.zones.iter().any(|z| z.objects.contains(&o.label));
        self.zones
            .iter()
            .filter(|z| !restricted || z.objects.contains(&o.label))
            .find(|z| z.contains(x, y))
            .map(|z| Some(z.name.clone()))
    }
}

impl MotionSettings {
    /// Every problem of these settings (empty when valid).
    pub fn problems(&self) -> Vec<String> {
        let mut p = Vec::new();
        if !CAMERA_PHOTO_WIDTHS.contains(&self.camera_photo_width) {
            p.push(
                "taille de la photo de la caméra : 1280, 1920 ou 0 (taille d'origine)".to_owned(),
            );
        }
        if !(1..=100).contains(&self.sensitivity) {
            p.push("la sensibilité doit être comprise entre 1 et 100".to_owned());
        }
        if self.zones.len() > MAX_ZONES {
            p.push(format!("{MAX_ZONES} zones au maximum"));
        }
        for z in &self.zones {
            if z.name.trim().is_empty() || z.name.len() > 64 {
                p.push("chaque zone doit avoir un nom (64 caractères au plus)".to_owned());
            }
            if !(3..=MAX_ZONE_POINTS).contains(&z.points.len()) {
                p.push(format!(
                    "zone {:?} : il faut entre 3 et {MAX_ZONE_POINTS} points",
                    z.name
                ));
            }
            if z.points.iter().flatten().any(|v| !(0.0..=1.0).contains(v)) {
                p.push(format!(
                    "zone {:?} : coordonnées hors de l'image (0 à 1)",
                    z.name
                ));
            }
            if !(1..=100).contains(&z.sensitivity) {
                p.push(format!(
                    "zone {:?} : la sensibilité doit être comprise entre 1 et 100",
                    z.name
                ));
            }
        }
        if self.masks.len() > MAX_MASKS {
            p.push(format!("{MAX_MASKS} masques au maximum"));
        }
        for m in &self.masks {
            let [x1, y1, x2, y2] = m.rect;
            if m.name.trim().is_empty() || m.name.len() > 64 {
                p.push("chaque masque doit avoir un nom (64 caractères au plus)".to_owned());
            }
            if !m.points.is_empty()
                && (!(3..=MAX_MASK_POINTS).contains(&m.points.len())
                    || m.points.iter().flatten().any(|v| !(0.0..=1.0).contains(v)))
            {
                p.push(format!(
                    "masque {:?} : polygone invalide (3 à {MAX_MASK_POINTS} points, de 0 à 1)",
                    m.name
                ));
            }
            if m.rect.iter().any(|v| !(0.0..=1.0).contains(v)) || x2 <= x1 || y2 <= y1 {
                p.push(format!(
                    "masque {:?} : rectangle invalide (0 à 1, fin après le début)",
                    m.name
                ));
            }
        }
        p.extend(crate::schedule::problems(&self.schedule, "programmation"));
        if self.lines.len() > MAX_LINES {
            p.push(format!("{MAX_LINES} lignes de passage au maximum"));
        }
        for l in &self.lines {
            if l.name.trim().is_empty() || l.name.len() > 64 {
                p.push("chaque ligne doit avoir un nom (64 caractères au plus)".to_owned());
            }
            let outside = l.a.iter().chain(&l.b).any(|v| !(0.0..=1.0).contains(v));
            let short = (l.a[0] - l.b[0]).hypot(l.a[1] - l.b[1]) < 0.02;
            if outside || short {
                p.push(format!(
                    "ligne {:?} : extrémités dans l'image (0 à 1) et assez éloignées",
                    l.name
                ));
            }
            if l.objects.len() > 16 || l.objects.iter().any(|o| o.is_empty() || o.len() > 64) {
                p.push(format!("ligne {:?} : objets invalides", l.name));
            }
            if l.presence && l.direction != CrossingDirection::Both {
                p.push(format!(
                    "ligne {:?} : le comptage des présences demande les deux sens",
                    l.name
                ));
            }
        }
        let mut names: Vec<&str> = self.lines.iter().map(|l| l.name.trim()).collect();
        names.sort_unstable();
        if names.windows(2).any(|w| w[0] == w[1]) {
            p.push("deux lignes de passage portent le même nom".to_owned());
        }
        p.extend(crate::timelapse::problems(&self.timelapses));
        if self.onvif_detections.len() > MAX_ONVIF_DETECTIONS {
            p.push(format!(
                "{MAX_ONVIF_DETECTIONS} détections de la caméra au maximum"
            ));
        }
        if self
            .onvif_detections
            .iter()
            .any(|t| t.trim().is_empty() || t.len() > 256)
        {
            p.push(
                "détection de la caméra invalide (sujet ONVIF de 1 à 256 caractères)".to_owned(),
            );
        }
        let mut topics: Vec<&str> = self.onvif_detections.iter().map(String::as_str).collect();
        topics.sort_unstable();
        if topics.windows(2).any(|w| w[0] == w[1]) {
            p.push("une détection de la caméra est cochée deux fois".to_owned());
        }
        if self.vision_objects.len() > 40
            || self
                .vision_objects
                .iter()
                .any(|l| l.trim().is_empty() || l.len() > 40)
        {
            p.push(
                "objets du modèle de vision invalides (40 au plus, de 1 à 40 caractères)"
                    .to_owned(),
            );
        }
        p
    }

    /// The masks as `[x1, y1, x2, y2]` rectangles (a polygon as bands
    /// covering it, [`PrivacyMask::rects`]).
    pub fn mask_rects(&self) -> Vec<[f32; 4]> {
        self.masks.iter().flat_map(PrivacyMask::rects).collect()
    }

    /// Whether the point `(x, y)` (picture fractions) is hidden by a mask.
    pub fn masked(&self, x: f32, y: f32) -> bool {
        self.masks.iter().any(|m| m.contains(x, y))
    }
}

/// Who is inside after `crossings`, in order (`true`: entering), starting
/// from nobody. Never below zero: an exit whose entry was missed is ignored.
pub fn presence(crossings: impl IntoIterator<Item = bool>) -> u64 {
    crossings.into_iter().fold(
        0,
        |n, entering| {
            if entering { n + 1 } else { n.saturating_sub(1) }
        },
    )
}

/// What was detected.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    /// Changes in the picture (no object recognition).
    Motion,
    /// Asked for (Home Assistant button, MQTT command), for a set time.
    Manual,
    /// Detected by the camera itself (its ONVIF events: person, animal,
    /// doorbell…), one of the detections chosen for it.
    Camera,
}

impl EventKind {
    /// Name stored in the database and sent by the API.
    pub fn as_str(self) -> &'static str {
        match self {
            EventKind::Motion => "motion",
            EventKind::Manual => "manual",
            EventKind::Camera => "camera",
        }
    }

    /// Kind stored as `name` (unknown names are motion events).
    pub fn from_name(name: &str) -> Self {
        match name {
            "manual" => EventKind::Manual,
            "camera" => EventKind::Camera,
            _ => EventKind::Motion,
        }
    }
}

/// An object recognized in an event picture by the optional AI provider.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DetectedObject {
    /// Label given by the provider (`person`, `car`…).
    pub label: String,
    /// Confidence, 0..1.
    pub score: f32,
    /// Box as fractions of the picture: `[x_min, y_min, x_max, y_max]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bbox: Option<[f32; 4]>,
    /// Detection zone the object is in, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone: Option<String>,
    /// License plate read on this vehicle (`AB123CD`, letters and digits
    /// only), when plate reading is on and the reading is sure enough.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plate: Option<String>,
    /// Owner of that plate, when it is one of `ai.known_plates`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plate_owner: Option<String>,
    /// Detected by the camera itself (ONVIF), not by the AI: no box, and
    /// its score is not a confidence.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_camera: bool,
    /// A vehicle at the same place as in an earlier event of the camera
    /// (`ignore_parked`): shown, but it does not count as something
    /// arriving.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub parked: bool,
}

impl DetectedObject {
    /// Whether the object counts as something there to report: not a
    /// parked vehicle.
    pub fn counts(&self) -> bool {
        !self.parked
    }
}

/// A detection event, ongoing (`end_ms` is `None`) or finished.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DetectionEvent {
    /// Database identifier.
    pub id: i64,
    /// Camera.
    pub camera: CameraId,
    /// What was detected.
    pub kind: EventKind,
    /// Start, in milliseconds since the Unix epoch.
    pub start_ms: i64,
    /// End, in milliseconds since the Unix epoch; `None` while ongoing.
    pub end_ms: Option<i64>,
    /// Largest fraction of a zone (or of the picture) that changed, 0..1.
    pub score: f32,
    /// Zones where motion was seen (empty without zones).
    pub zones: Vec<String>,
    /// Whether a thumbnail picture exists.
    pub has_thumbnail: bool,
    /// Objects recognized in the thumbnail (optional AI; empty without it).
    pub objects: Vec<DetectedObject>,
    /// Journey between cameras it belongs to: the identifier of the first
    /// event of the journey (see [`crate::journey`]).
    pub journey: Option<i64>,
    /// A sentence describing the event, written by the vision language
    /// model (`[ai.vision]`), if the camera asks for it.
    pub description: Option<String>,
    /// Name of the person recognized during the event by the built-in face
    /// recognition (`[ai.faces]`), if live recognition is on and a known face
    /// was seen. `None`: nobody recognized, or recognition off.
    pub person: Option<String>,
    /// Cosine similarity of the recognized person's best match (0..=1), paired
    /// with [`Self::person`].
    pub person_score: Option<f32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_objects_in_zones() {
        // Path on the left half of the picture, for persons only.
        let settings = MotionSettings {
            enabled: true,
            sensitivity: 50,
            zones: vec![MotionZone {
                name: "Allée".into(),
                points: vec![[0.0, 0.5], [0.5, 0.5], [0.5, 1.0], [0.0, 1.0]],
                sensitivity: 50,
                objects: vec!["person".into()],
            }],
            objects: Vec::new(),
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
            detected_by: DetectedBy::Rustnvr,
            no_ai: false,
            keep_counts: false,
            confirm_people: false,
            ignore_parked: false,
            motion_while_turning: false,
            vision: false,
            vision_objects: Vec::new(),
            vision_check: false,
        };
        let object = |label: &str, bbox: [f32; 4]| DetectedObject {
            label: label.into(),
            score: 0.9,
            bbox: Some(bbox),
            zone: None,
            plate: None,
            plate_owner: None,
            by_camera: false,
            parked: false,
        };
        // Feet in the path: counts, in « Allée ».
        assert_eq!(
            settings.locate(&object("person", [0.1, 0.2, 0.3, 0.8])),
            Some(Some("Allée".into()))
        );
        // Head over the hedge but feet on the pavement (right half): no.
        assert_eq!(
            settings.locate(&object("person", [0.6, 0.2, 0.8, 0.9])),
            None
        );
        // A car is not restricted to the path, but there are zones: it counts
        // inside any of them, never outside.
        assert_eq!(
            settings.locate(&object("car", [0.1, 0.6, 0.3, 0.9])),
            Some(Some("Allée".into()))
        );
        assert_eq!(settings.locate(&object("car", [0.6, 0.2, 0.9, 0.9])), None);
        // Without a box it cannot be placed in a zone.
        let unplaced = DetectedObject {
            bbox: None,
            ..object("car", [0.0; 4])
        };
        assert_eq!(settings.locate(&unplaced), None);
        // Without zones: anywhere.
        let whole = MotionSettings {
            zones: Vec::new(),
            ..settings.clone()
        };
        assert_eq!(whole.locate(&unplaced), Some(None));
        assert_eq!(
            whole.locate(&object("car", [0.6, 0.2, 0.9, 0.9])),
            Some(None)
        );
        // Objects of the camera: a car is not wanted at all.
        let persons_only = MotionSettings {
            objects: vec!["person".into()],
            ..settings
        };
        assert_eq!(
            persons_only.locate(&object("car", [0.1, 0.6, 0.3, 0.9])),
            None
        );
    }

    #[test]
    fn offers_counts_by_object_and_zone() {
        let zone = |name: &str, objects: &[&str]| MotionZone {
            name: name.into(),
            points: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]],
            sensitivity: 50,
            objects: objects.iter().map(|o| (*o).to_owned()).collect(),
        };
        let mut s = MotionSettings {
            objects: vec!["person".into(), "car".into()],
            zones: vec![zone("Allée", &["car"]), zone("Terrasse", &[])],
            ..MotionSettings::default()
        };
        let named = |s: &MotionSettings| -> Vec<String> {
            s.counters()
                .into_iter()
                .map(|(z, l)| format!("{}:{l}", z.unwrap_or_default()))
                .collect()
        };
        // Cars only in the zone that lists them; persons, listed by none,
        // in every zone.
        assert_eq!(
            named(&s),
            [
                ":person",
                ":car",
                "Allée:person",
                "Allée:car",
                "Terrasse:person"
            ]
        );
        s.objects.clear();
        assert!(s.counters().is_empty(), "every object: no count");
        s.objects = vec!["dog".into()];
        s.no_ai = true;
        assert!(s.counters().is_empty(), "no AI: no count");
    }

    #[test]
    fn counts_who_is_inside() {
        assert_eq!(presence([]), 0);
        assert_eq!(presence([true, true, false]), 1);
        // A missed entry: the exit does not go below zero, the next entry counts.
        assert_eq!(presence([false, true]), 1);
        assert_eq!(presence([true, false, false, false, true, true]), 2);
        let line = CrossingLine {
            name: "porte".into(),
            a: [0.1, 0.5],
            b: [0.9, 0.5],
            direction: CrossingDirection::Forward,
            objects: Vec::new(),
            presence: true,
        };
        let s = MotionSettings {
            lines: vec![line],
            ..MotionSettings::default()
        };
        assert_eq!(s.problems().len(), 1, "presence needs both directions");
    }

    #[test]
    fn checks_and_applies_masks() {
        let mask = |rect| PrivacyMask {
            name: "rue".into(),
            rect,
            points: Vec::new(),
        };
        let s = MotionSettings {
            masks: vec![mask([0.6, 0.0, 1.0, 0.3])],
            ..MotionSettings::default()
        };
        assert!(s.problems().is_empty());
        assert!(s.masked(0.8, 0.1) && !s.masked(0.5, 0.1) && !s.masked(0.8, 0.5));
        assert_eq!(s.mask_rects(), vec![[0.6, 0.0, 1.0, 0.3]]);
        let bad = MotionSettings {
            masks: vec![mask([0.5, 0.5, 0.4, 0.9]), mask([0.0, 0.0, 1.2, 1.0])],
            ..MotionSettings::default()
        };
        assert_eq!(bad.problems().len(), 2, "{:?}", bad.problems());
        // A polygon: two points are not enough, nor a corner outside.
        let poly = |points: Vec<[f32; 2]>| PrivacyMask {
            name: "fenêtre".into(),
            rect: [0.0, 0.0, 1.0, 1.0],
            points,
        };
        let bad = MotionSettings {
            masks: vec![
                poly(vec![[0.1, 0.1], [0.2, 0.2]]),
                poly(vec![[0.1, 0.1], [0.2, 0.2], [1.5, 0.3]]),
            ],
            ..MotionSettings::default()
        };
        assert_eq!(bad.problems().len(), 2, "{:?}", bad.problems());
    }

    #[test]
    fn polygon_masks_are_covered_by_their_bands() {
        // A triangle: point at the top, wide at the bottom.
        let m = PrivacyMask {
            name: "toit".into(),
            rect: [0.2, 0.1, 0.8, 0.7],
            points: vec![[0.5, 0.1], [0.8, 0.7], [0.2, 0.7]],
        };
        assert!(m.contains(0.5, 0.5));
        assert!(!m.contains(0.25, 0.2), "outside, beside the point");
        let rects = m.rects();
        assert!(rects.len() > 10, "{} bands", rects.len());
        let covered = |x: f32, y: f32| {
            rects
                .iter()
                .any(|r| x >= r[0] && x <= r[2] && y >= r[1] && y <= r[3])
        };
        // Every point of the polygon is under a band.
        for i in 0..=100 {
            for j in 0..=100 {
                let (x, y) = (i as f32 / 100.0, j as f32 / 100.0);
                if m.contains(x, y) {
                    assert!(covered(x, y), "({x}, {y}) shows");
                }
            }
        }
        // But not much more: the top corners of the box stay visible.
        assert!(!covered(0.21, 0.12) && !covered(0.79, 0.12));
        // A square polygon is one rectangle.
        let square = PrivacyMask {
            name: "carré".into(),
            rect: [0.1, 0.1, 0.4, 0.4],
            points: vec![[0.1, 0.1], [0.4, 0.1], [0.4, 0.4], [0.1, 0.4]],
        };
        let r = square.rects();
        assert_eq!(r.len(), 1, "{r:?}");
        assert!((r[0][0] - 0.1).abs() < 1e-6 && (r[0][3] - 0.4).abs() < 1e-5);
        // A concave U: its middle band is covered whole (wider, never less).
        let s = MotionSettings {
            masks: vec![PrivacyMask {
                name: "u".into(),
                rect: [0.0, 0.0, 1.0, 1.0],
                points: vec![
                    [0.0, 0.0],
                    [0.3, 0.0],
                    [0.3, 0.6],
                    [0.7, 0.6],
                    [0.7, 0.0],
                    [1.0, 0.0],
                    [1.0, 1.0],
                    [0.0, 1.0],
                ],
            }],
            ..MotionSettings::default()
        };
        assert!(!s.masked(0.5, 0.3), "inside the U: seen by detection");
        assert!(s.masked(0.5, 0.8));
    }

    #[test]
    fn camera_photo_width_has_a_default_and_three_choices() {
        // Older settings (no width) keep 1920; the default is not written.
        let old: MotionSettings = toml::from_str(
            "enabled = true
sensitivity = 50
camera_photo = true",
        )
        .expect("old");
        assert_eq!(old.camera_photo_width, 1920);
        assert!(
            !toml::to_string(&old)
                .expect("toml")
                .contains("camera_photo_width")
        );
        for w in CAMERA_PHOTO_WIDTHS {
            let s = MotionSettings {
                camera_photo_width: w,
                ..MotionSettings::default()
            };
            assert!(s.problems().is_empty(), "{w}");
        }
        let odd = MotionSettings {
            camera_photo_width: 1000,
            ..MotionSettings::default()
        };
        assert_eq!(odd.problems().len(), 1);
    }

    #[test]
    fn validates_settings() {
        assert!(MotionSettings::default().problems().is_empty());
        let bad = MotionSettings {
            enabled: true,
            sensitivity: 0,
            zones: vec![MotionZone {
                name: " ".into(),
                points: vec![[0.0, 0.0], [1.5, 0.0]],
                sensitivity: 101,
                objects: Vec::new(),
            }],
            objects: Vec::new(),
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
            detected_by: DetectedBy::Rustnvr,
            no_ai: false,
            keep_counts: false,
            confirm_people: false,
            ignore_parked: false,
            motion_while_turning: false,
            vision: false,
            vision_objects: Vec::new(),
            vision_check: false,
        };
        assert_eq!(bad.problems().len(), 5, "{:?}", bad.problems());
        let camera = |topics: &[&str]| MotionSettings {
            onvif_detections: topics.iter().map(|t| (*t).to_owned()).collect(),
            ..MotionSettings::default()
        };
        assert!(
            camera(&["RuleEngine/MyRuleDetector/PeopleDetect"])
                .problems()
                .is_empty()
        );
        assert_eq!(camera(&["a", "a"]).problems().len(), 1);
        assert_eq!(camera(&[" "]).problems().len(), 1);
        let many: Vec<String> = (0..=MAX_ONVIF_DETECTIONS)
            .map(|i| format!("t{i}"))
            .collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        assert_eq!(camera(&many).problems().len(), 1);
        // Not written when empty: an older version still reads the settings.
        let written = toml::to_string(&MotionSettings::default()).expect("toml");
        assert!(!written.contains("onvif_detections"));
    }

    #[test]
    fn detected_by_chooses_what_opens_events() {
        let topics = vec!["RuleEngine/MyRuleDetector/PeopleDetect".to_owned()];
        let s = |enabled, detected_by| MotionSettings {
            enabled,
            detected_by,
            onvif_detections: topics.clone(),
            ..MotionSettings::default()
        };
        let rustnvr = s(true, DetectedBy::Rustnvr);
        assert!(rustnvr.motion_analysed());
        assert!(rustnvr.camera_detections().is_empty());
        let camera = s(true, DetectedBy::Camera);
        assert!(!camera.motion_analysed());
        assert_eq!(camera.camera_detections(), topics.as_slice());
        let both = s(true, DetectedBy::Both);
        assert!(both.motion_analysed());
        assert_eq!(both.camera_detections(), topics.as_slice());
        // Off: nothing at all, the choices stay.
        let off = s(false, DetectedBy::Both);
        assert!(!off.motion_analysed());
        assert!(off.camera_detections().is_empty());
        // Older settings (no `detected_by`) are RustNVR's detection.
        let old: MotionSettings =
            toml::from_str("enabled = true\nsensitivity = 50\nzones = []").expect("toml");
        assert_eq!(old.detected_by, DetectedBy::Rustnvr);
        assert!(!old.no_ai);
        // Written only when not the default.
        let written = toml::to_string(&MotionSettings::default()).expect("toml");
        assert!(!written.contains("detected_by") && !written.contains("no_ai"));
        let written = toml::to_string(&s(true, DetectedBy::Camera)).expect("toml");
        assert!(written.contains("detected_by = \"camera\""), "{written}");
    }
}
