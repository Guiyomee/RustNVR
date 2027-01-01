//! Motion detection on small grey pictures: difference with a slowly
//! adapting background, counted inside zones.
//!
//! Pure computation, independent of video decoding, so that it can be tested
//! with synthetic pictures. A 320×180 picture costs well under a millisecond.

use rustnvr_core::MotionSettings;

/// Background adaptation time constant: a change that stays (a parked car,
/// a shadow) stops counting as motion after a few times this duration.
const BACKGROUND_SECONDS: f32 = 4.0;
/// Time constant for pixels that did not change since the previous picture:
/// what stays still (the background uncovered by an object that left, a
/// parked car) joins the background quickly, which shortens the "ghost" an
/// object leaves behind; moving objects keep changing and are not absorbed.
const STILL_SECONDS: f32 = 1.0;
/// Largest grey level change between two pictures for a pixel to be still.
const STILL_PIXEL_THRESHOLD: u8 = 6;
/// Above this fraction of changed pixels in the whole picture, the change is
/// taken for a lighting change (day/night switch, auto exposure, a cloud)
/// rather than motion: the background is reset.
const LIGHTING_CHANGE_RATIO: f32 = 0.6;
/// Pixel difference used for the lighting change test.
const LIGHTING_PIXEL_THRESHOLD: u8 = 25;
/// When the whole view changes at once, this tells a camera that was moved
/// (its structure, the edges, changed) from a lighting change (day/night,
/// a cloud, auto exposure: the same scene, only brighter or darker). It is
/// the Pearson correlation between the background and the new picture:
/// lighting keeps it high (edges still line up), a move breaks it. Below
/// this, the view is taken for a different scene.
const MOVE_CORRELATION_MAX: f32 = 0.5;
/// The broken-structure state must last this long before the camera is
/// reported moved, so a large object passing close to the lens, or a hand
/// over it, does not raise it.
const MOVE_SECONDS: f32 = 3.0;
/// With `ignore_specks`, smallest patch of changed pixels that counts, as a
/// share of the picture: 64 pixels of a 320×180 picture. Measured on night
/// recordings: the specks of a pile of branches by the lens no longer make
/// events, a person walking by still does (docs/MESURES.md).
const SPECK_SHARE: f32 = 64.0 / (320.0 * 180.0);

/// Grey level difference above which a pixel changed, for a sensitivity of 1..100.
fn pixel_threshold(sensitivity: u8) -> u8 {
    let s = u32::from(sensitivity.clamp(1, 100));
    // 1 → 40, 50 → 25, 100 → 10.
    (10 + (100 - s) * 30 / 99) as u8
}

/// Fraction of a zone that must change, for a sensitivity of 1..100.
fn min_changed_ratio(sensitivity: u8) -> f32 {
    let s = f32::from(sensitivity.clamp(1, 100));
    // 1 → 2 %, 50 → about 1 %, 100 → 0.1 %.
    0.001 + (100.0 - s) / 99.0 * 0.019
}

struct Zone {
    /// Indices of the pixels inside the zone.
    pixels: Vec<u32>,
    threshold: u8,
    min_ratio: f32,
}

/// Result of analysing one picture.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Analysis {
    /// Motion in at least one zone.
    pub motion: bool,
    /// Largest changed fraction among zones, 0..1.
    pub score: f32,
    /// Indices of the zones with motion (into the settings' zones; empty
    /// without zones).
    pub zones: Vec<usize>,
    /// Centre of the changed pixels (picture fractions), with motion.
    pub centre: Option<[f32; 2]>,
    /// Box around the largest patch of changed pixels, `[x1, y1, x2, y2]`
    /// in picture fractions, with motion: scattered single pixels and the
    /// camera's clock are left out ([`motion_area`]). The AI looks there
    /// more closely when nothing it recognized covers it.
    pub area: Option<[f32; 4]>,
    /// Change in the "camera moved" state, when it changes: `Some(true)` once
    /// the view has been found moved (structure broken and lasting), and
    /// `Some(false)` once it settles back. `None` means no change.
    pub moved: Option<bool>,
}

/// Side, in pixels of the analysed picture, of the square cells in which
/// [`Analysis::area`] counts the changed pixels.
const AREA_CELL: usize = 8;

/// Changed pixels for a cell to count in [`Analysis::area`]: single pixels
/// of image noise, compression or leaves, scattered all over the picture,
/// do not (gogui63's terrace, 13/12: a few dozen of them around a cat of
/// about fifty).
const AREA_CELL_MIN: u32 = 3;

/// Share of the picture height, at the top and at the bottom, where cameras
/// print their clock: a group of cells held in it is left out of
/// [`Analysis::area`] (its digits change every second).
const CLOCK_BAND: f32 = 0.08;

/// Box (`[x1, y1, x2, y2]`, picture fractions) around the largest group of
/// neighbouring cells holding at least [`AREA_CELL_MIN`] changed pixels
/// each, `cells` being the changed pixels per [`AREA_CELL`] cell, row by
/// row, `columns` cells wide, of a `width`×`height` picture. Groups held in
/// the clock bands are left out. `None` without any group.
fn motion_area(cells: &[u32], columns: usize, width: usize, height: usize) -> Option<[f32; 4]> {
    if columns == 0 {
        return None;
    }
    let rows = cells.len() / columns;
    let band = (height as f32 * CLOCK_BAND) as usize;
    let mut seen = vec![false; cells.len()];
    let mut best: Option<(u32, [usize; 4])> = None;
    let mut stack = Vec::new();
    for start in 0..cells.len() {
        if seen[start] || cells[start] < AREA_CELL_MIN {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let (mut total, mut b) = (0u32, [columns, rows, 0, 0]);
        while let Some(i) = stack.pop() {
            let (cx, cy) = (i % columns, i / columns);
            total += cells[i];
            b = [b[0].min(cx), b[1].min(cy), b[2].max(cx), b[3].max(cy)];
            for ny in cy.saturating_sub(1)..=(cy + 1).min(rows - 1) {
                for nx in cx.saturating_sub(1)..=(cx + 1).min(columns - 1) {
                    let n = ny * columns + nx;
                    if !seen[n] && cells[n] >= AREA_CELL_MIN {
                        seen[n] = true;
                        stack.push(n);
                    }
                }
            }
        }
        let (top, bottom) = (b[1] * AREA_CELL, ((b[3] + 1) * AREA_CELL).min(height));
        if bottom <= band || top >= height.saturating_sub(band) {
            continue;
        }
        if best.is_none_or(|(t, _)| total > t) {
            best = Some((total, b));
        }
    }
    let (_, [x1, y1, x2, y2]) = best?;
    Some([
        (x1 * AREA_CELL) as f32 / width as f32,
        (y1 * AREA_CELL) as f32 / height as f32,
        ((x2 + 1) * AREA_CELL).min(width) as f32 / width as f32,
        ((y2 + 1) * AREA_CELL).min(height) as f32 / height as f32,
    ])
}

/// Motion detector for one camera and one picture size.
pub struct Detector {
    width: usize,
    height: usize,
    alpha: f32,
    alpha_still: f32,
    /// Previous blurred picture.
    previous: Vec<u8>,
    background: Vec<f32>,
    blurred: Vec<u8>,
    zones: Vec<Zone>,
    /// Whether `zones` come from the settings (else: the whole picture).
    has_zones: bool,
    /// Pixels not hidden by a mask, for the centre of motion.
    visible: Vec<u32>,
    /// Change threshold for the centre of motion.
    centre_threshold: u8,
    /// Changed pixels count only in a patch of at least this many touching
    /// pixels (0: every changed pixel counts).
    min_blob: usize,
    /// Changed pixels of the zone being counted (1), then visited (2).
    mask: Vec<u8>,
    /// Pixels still to visit while measuring a patch.
    stack: Vec<u32>,
    /// Consecutive pictures whose structure stays broken against the view
    /// held before the change began (a moved camera, not a lighting change).
    moved_frames: u32,
    /// `moved_frames` needed before the camera is reported moved.
    move_needed: u32,
    /// Whether the camera is currently in the "moved" state (reported, not yet
    /// settled back): the transitions in and out are what [`Analysis::moved`]
    /// carries.
    moved_state: bool,
    /// The background as it was just before a suspected move began, kept to
    /// tell a lasting new scene from a brief one (the live background is
    /// overwritten by the new view at once). `None` while the view is settled.
    before_move: Option<Vec<f32>>,
}

/// Changed pixels of `mask` (1 per changed pixel) in patches of at least
/// `min_blob` touching pixels (8 neighbours); scattered specks (raindrops,
/// snowflakes, insects lit by the infrared) are left out. Marks what it
/// visits with 2.
fn large_blobs(
    mask: &mut [u8],
    stack: &mut Vec<u32>,
    width: usize,
    height: usize,
    min_blob: usize,
) -> usize {
    let mut kept = 0;
    for start in 0..mask.len() {
        if mask[start] != 1 {
            continue;
        }
        mask[start] = 2;
        stack.clear();
        stack.push(start as u32);
        let mut size = 0;
        while let Some(p) = stack.pop() {
            size += 1;
            let (x, y) = (p as usize % width, p as usize / width);
            for ny in y.saturating_sub(1)..=(y + 1).min(height - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                    let n = ny * width + nx;
                    if mask[n] == 1 {
                        mask[n] = 2;
                        stack.push(n as u32);
                    }
                }
            }
        }
        if size >= min_blob {
            kept += size;
        }
    }
    kept
}

/// Pearson correlation between the background `bg` and the current picture
/// `cur` (same length). 1: identical structure up to brightness/contrast (a
/// lighting change); near 0: unrelated (a different scene, a moved camera).
/// A flat picture (no variation) gives 0.
fn correlation(bg: &[f32], cur: &[u8]) -> f32 {
    let n = bg.len().min(cur.len());
    if n == 0 {
        return 0.0;
    }
    let (mut sa, mut sb) = (0.0f64, 0.0f64);
    for i in 0..n {
        sa += f64::from(bg[i]);
        sb += f64::from(cur[i]);
    }
    let (ma, mb) = (sa / n as f64, sb / n as f64);
    let (mut cov, mut va, mut vb) = (0.0f64, 0.0f64, 0.0f64);
    for i in 0..n {
        let (da, db) = (f64::from(bg[i]) - ma, f64::from(cur[i]) - mb);
        cov += da * db;
        va += da * da;
        vb += db * db;
    }
    if va <= 0.0 || vb <= 0.0 {
        return 0.0;
    }
    (cov / (va.sqrt() * vb.sqrt())) as f32
}

/// Indices of the pixels of a `width`×`height` picture that no privacy mask
/// hides.
pub fn visible_pixels(width: usize, height: usize, settings: &MotionSettings) -> Vec<u32> {
    (0..(width * height) as u32)
        .filter(|&p| {
            let (x, y) = (p as usize % width, p as usize / width);
            !settings.masked(
                (x as f32 + 0.5) / width as f32,
                (y as f32 + 0.5) / height as f32,
            )
        })
        .collect()
}

/// Even-odd point-in-polygon test.
fn inside(x: f32, y: f32, poly: &[[f32; 2]]) -> bool {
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

impl Detector {
    /// Width and height of the analysed pictures.
    pub fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    /// Detector for `width`×`height` grey pictures analysed `fps` times per second.
    pub fn new(width: usize, height: usize, fps: u32, settings: &MotionSettings) -> Self {
        let mut zones: Vec<Zone> = settings
            .zones
            .iter()
            .filter(|z| z.points.len() >= 3)
            .map(|z| {
                let mut pixels = Vec::new();
                for y in 0..height {
                    for x in 0..width {
                        // Pixel centres, in picture fractions.
                        let (fx, fy) = (
                            (x as f32 + 0.5) / width as f32,
                            (y as f32 + 0.5) / height as f32,
                        );
                        if inside(fx, fy, &z.points) && !settings.masked(fx, fy) {
                            pixels.push((y * width + x) as u32);
                        }
                    }
                }
                Zone {
                    pixels,
                    threshold: pixel_threshold(z.sensitivity),
                    min_ratio: min_changed_ratio(z.sensitivity),
                }
            })
            .collect();
        let visible = visible_pixels(width, height, settings);
        let has_zones = !zones.is_empty();
        if !has_zones {
            zones.push(Zone {
                pixels: visible.clone(),
                threshold: pixel_threshold(settings.sensitivity),
                min_ratio: min_changed_ratio(settings.sensitivity),
            });
        }
        Self {
            width,
            height,
            alpha: 1.0 / (fps.max(1) as f32 * BACKGROUND_SECONDS),
            alpha_still: (1.0 / (fps.max(1) as f32 * STILL_SECONDS)).min(1.0),
            previous: Vec::new(),
            background: Vec::new(),
            blurred: vec![0; width * height],
            zones,
            has_zones,
            visible,
            centre_threshold: pixel_threshold(settings.sensitivity),
            min_blob: if settings.ignore_specks {
                ((width * height) as f32 * SPECK_SHARE).round().max(4.0) as usize
            } else {
                0
            },
            mask: vec![0; width * height],
            stack: Vec::new(),
            moved_frames: 0,
            move_needed: (fps.max(1) as f32 * MOVE_SECONDS).round().max(1.0) as u32,
            moved_state: false,
            before_move: None,
        }
    }

    /// Takes the next picture as the background, as at the start: the
    /// whole picture changed (a motorised camera turned).
    pub fn relearn(&mut self) {
        self.background.clear();
        self.previous.clear();
        self.moved_frames = 0;
        self.moved_state = false;
        self.before_move = None;
    }

    /// Counts changed pixels only in patches of at least `pixels` touching
    /// pixels (0 or 1: all of them).
    pub fn set_min_blob(&mut self, pixels: usize) {
        self.min_blob = pixels;
    }

    /// 3×3 box blur, to remove sensor and compression noise.
    fn blur(&mut self, picture: &[u8]) {
        let (w, h) = (self.width, self.height);
        for y in 0..h {
            let (y0, y1) = (y.saturating_sub(1), (y + 1).min(h - 1));
            for x in 0..w {
                let (x0, x1) = (x.saturating_sub(1), (x + 1).min(w - 1));
                let mut sum = 0u32;
                let mut n = 0u32;
                for yy in y0..=y1 {
                    for xx in x0..=x1 {
                        sum += u32::from(picture[yy * w + xx]);
                        n += 1;
                    }
                }
                self.blurred[y * w + x] = (sum / n) as u8;
            }
        }
    }

    /// Analyses the next picture (`width`×`height` bytes, one per pixel).
    pub fn process(&mut self, picture: &[u8]) -> Analysis {
        if picture.len() != self.width * self.height {
            return Analysis::default();
        }
        self.blur(picture);
        if self.background.is_empty() {
            self.background = self.blurred.iter().map(|&v| f32::from(v)).collect();
            self.previous = self.blurred.clone();
            return Analysis::default();
        }
        let diff = |i: usize, bg: &[f32], cur: &[u8]| (f32::from(cur[i]) - bg[i]).abs();

        let lighting = self
            .blurred
            .iter()
            .enumerate()
            .filter(|&(i, _)| {
                diff(i, &self.background, &self.blurred) > f32::from(LIGHTING_PIXEL_THRESHOLD)
            })
            .count() as f32
            / self.blurred.len() as f32;
        // Has the camera been moved? A lighting change (day/night, a cloud,
        // auto exposure) keeps the structure of the view — edges still line up,
        // a high correlation; a move breaks it. A whole-view change starts the
        // watch, keeping the view held just before (`before_move`), because the
        // live background is overwritten by the new scene at once. The move is
        // confirmed only once the new scene has stayed uncorrelated with that
        // held view long enough (`move_needed`), and reported once.
        let mut out = Analysis::default();
        if self.before_move.is_none() && lighting > LIGHTING_CHANGE_RATIO {
            self.before_move = Some(self.background.clone());
        }
        if let Some(reference) = &self.before_move {
            if correlation(reference, &self.blurred) < MOVE_CORRELATION_MAX {
                self.moved_frames = self.moved_frames.saturating_add(1);
                if self.moved_frames >= self.move_needed && !self.moved_state {
                    out.moved = Some(true);
                    self.moved_state = true;
                }
            } else {
                // Back to the view held before (a brief cover, a passing
                // object, the light coming back): not, or no longer, a move.
                if self.moved_state {
                    out.moved = Some(false);
                }
                self.moved_frames = 0;
                self.moved_state = false;
                self.before_move = None;
            }
        }

        if lighting > LIGHTING_CHANGE_RATIO {
            for (b, &c) in self.background.iter_mut().zip(&self.blurred) {
                *b = f32::from(c);
            }
            self.previous.copy_from_slice(&self.blurred);
            return out;
        }

        for (index, zone) in self.zones.iter().enumerate() {
            if zone.pixels.is_empty() {
                continue;
            }
            let t = f32::from(zone.threshold);
            let changed = if self.min_blob > 1 {
                self.mask.fill(0);
                for &p in &zone.pixels {
                    if diff(p as usize, &self.background, &self.blurred) > t {
                        self.mask[p as usize] = 1;
                    }
                }
                large_blobs(
                    &mut self.mask,
                    &mut self.stack,
                    self.width,
                    self.height,
                    self.min_blob,
                )
            } else {
                zone.pixels
                    .iter()
                    .filter(|&&p| diff(p as usize, &self.background, &self.blurred) > t)
                    .count()
            };
            let ratio = changed as f32 / zone.pixels.len() as f32;
            out.score = out.score.max(ratio);
            if ratio >= zone.min_ratio {
                out.motion = true;
                if self.has_zones {
                    out.zones.push(index);
                }
            }
        }
        if out.motion {
            // Centre of what changed, for the crossing lines.
            let t = f32::from(self.centre_threshold);
            let (mut sx, mut sy, mut n) = (0.0f64, 0.0f64, 0u32);
            // Changed pixels per cell, for the area.
            let columns = self.width.div_ceil(AREA_CELL);
            let mut cells = vec![0u32; columns * self.height.div_ceil(AREA_CELL)];
            for &p in &self.visible {
                if diff(p as usize, &self.background, &self.blurred) > t {
                    let p = p as usize;
                    let (x, y) = (p % self.width, p / self.width);
                    sx += x as f64 + 0.5;
                    sy += y as f64 + 0.5;
                    cells[(y / AREA_CELL) * columns + x / AREA_CELL] += 1;
                    n += 1;
                }
            }
            if n > 0 {
                out.centre = Some([
                    (sx / f64::from(n) / self.width as f64) as f32,
                    (sy / f64::from(n) / self.height as f64) as f32,
                ]);
                out.area = motion_area(&cells, columns, self.width, self.height);
            }
        }
        let (a, still) = (self.alpha, self.alpha_still);
        for ((b, &c), &p) in self
            .background
            .iter_mut()
            .zip(&self.blurred)
            .zip(&self.previous)
        {
            let rate = if c.abs_diff(p) <= STILL_PIXEL_THRESHOLD {
                still
            } else {
                a
            };
            *b += rate * (f32::from(c) - *b);
        }
        self.previous.copy_from_slice(&self.blurred);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustnvr_core::MotionZone;

    const W: usize = 160;
    const H: usize = 90;

    /// Textured background with a bright square at `(x, y)` if any.
    fn picture(square: Option<(usize, usize)>, offset: u8) -> Vec<u8> {
        let mut p: Vec<u8> = (0..W * H)
            .map(|i| 60 + ((i * 7 + i / W * 13) % 20) as u8 + offset)
            .collect();
        if let Some((sx, sy)) = square {
            for y in sy..sy + 20 {
                for x in sx..sx + 20 {
                    p[y * W + x] = 220;
                }
            }
        }
        p
    }

    fn settings(zones: Vec<MotionZone>) -> MotionSettings {
        MotionSettings {
            enabled: true,
            sensitivity: 50,
            zones,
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
            detected_by: rustnvr_core::DetectedBy::Rustnvr,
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

    #[test]
    fn detects_a_moving_object_and_ignores_still_pictures() {
        let mut d = Detector::new(W, H, 5, &settings(Vec::new()));
        for _ in 0..5 {
            assert!(!d.process(&picture(None, 0)).motion);
        }
        let a = d.process(&picture(Some((10, 10)), 0));
        assert!(a.motion && a.score > 0.02, "{a:?}");
        assert!(a.zones.is_empty());
        // Noise-level changes are not motion.
        assert!(!d.process(&picture(None, 2)).motion);
    }

    #[test]
    fn area_surrounds_what_moves() {
        let mut d = Detector::new(W, H, 5, &settings(Vec::new()));
        for _ in 0..5 {
            assert!(d.process(&picture(None, 0)).area.is_none());
        }
        // A 20×20 square at (100, 40): the area holds it, one cell of blur
        // around at most.
        let a = d.process(&picture(Some((100, 40)), 0));
        let [x1, y1, x2, y2] = a.area.expect("area with motion");
        let px = |v: f32, n: usize| v * n as f32;
        let cell = AREA_CELL as f32;
        assert!(
            px(x1, W) <= 100.0 && px(x1, W) >= 100.0 - 2.0 * cell,
            "{a:?}"
        );
        assert!(
            px(x2, W) >= 120.0 && px(x2, W) <= 120.0 + 2.0 * cell,
            "{a:?}"
        );
        assert!(px(y1, H) <= 40.0 && px(y1, H) >= 40.0 - 2.0 * cell, "{a:?}");
        assert!(px(y2, H) >= 60.0 && px(y2, H) <= 60.0 + 2.0 * cell, "{a:?}");
    }

    #[test]
    fn area_leaves_out_scattered_pixels_and_the_clock() {
        // 320×180 in 8-pixel cells: 40 columns, 23 rows.
        let (cols, rows) = (40, 23);
        let mut cells = vec![0u32; cols * rows];
        // Single changed pixels all over the picture.
        for i in (0..cells.len()).step_by(7) {
            cells[i] = 1;
        }
        // The clock, top left, and a cat across two cells in the middle.
        cells[2] = 12;
        cells[3] = 12;
        cells[10 * cols + 20] = 6;
        cells[10 * cols + 21] = 5;
        let a = motion_area(&cells, cols, 320, 180).expect("area");
        assert_eq!(
            a,
            [160.0 / 320.0, 80.0 / 180.0, 176.0 / 320.0, 88.0 / 180.0]
        );
        // Nothing but noise and the clock: no area.
        cells[10 * cols + 20] = 0;
        cells[10 * cols + 21] = 0;
        assert_eq!(motion_area(&cells, cols, 320, 180), None);
        // Something larger reaching into the top band (a person's head)
        // counts.
        for r in 0..6 {
            cells[r * cols + 30] = 20;
        }
        let a = motion_area(&cells, cols, 320, 180).expect("person");
        assert_eq!(a, [240.0 / 320.0, 0.0, 248.0 / 320.0, 48.0 / 180.0]);
    }

    #[test]
    fn specks_can_be_ignored_but_not_objects() {
        // 2×2 bright specks every 12 pixels, like raindrops lit by the
        // infrared: plenty of changed pixels, none in a large patch.
        let specks = || {
            let mut p = picture(None, 0);
            for y in (4..H - 4).step_by(12) {
                for x in (4..W - 4).step_by(12) {
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        p[(y + dy) * W + x + dx] = 255;
                    }
                }
            }
            p
        };
        let mut plain = Detector::new(W, H, 5, &settings(Vec::new()));
        let mut filtered = Detector::new(
            W,
            H,
            5,
            &MotionSettings {
                ignore_specks: true,
                ..settings(Vec::new())
            },
        );
        for d in [&mut plain, &mut filtered] {
            d.process(&picture(None, 0));
        }
        assert!(
            plain.process(&specks()).motion,
            "specks are motion as usual"
        );
        assert!(!filtered.process(&specks()).motion, "specks ignored");
        let a = filtered.process(&picture(Some((10, 10)), 0));
        assert!(a.motion && a.score > 0.02, "an object still counts: {a:?}");
    }

    #[test]
    fn the_background_is_learnt_again_after_the_camera_turned() {
        let mut d = Detector::new(W, H, 5, &settings(Vec::new()));
        d.process(&picture(None, 0));
        // The camera turned: a bright square where there was none, seen as
        // motion until the slow background takes it in.
        assert!(d.process(&picture(Some((60, 30)), 0)).motion);
        d.relearn();
        // The new view is the background at once.
        assert!(!d.process(&picture(Some((60, 30)), 0)).motion);
        assert!(!d.process(&picture(Some((60, 30)), 0)).motion);
        // And what moves in it is seen.
        assert!(d.process(&picture(Some((10, 10)), 0)).motion);
    }

    #[test]
    fn lighting_changes_reset_the_background() {
        let mut d = Detector::new(W, H, 5, &settings(Vec::new()));
        d.process(&picture(None, 0));
        assert!(!d.process(&picture(None, 100)).motion, "global change");
        assert!(!d.process(&picture(None, 100)).motion, "new background");
    }

    /// A different scene: the whole view changes and its structure too (used
    /// to stand for a moved camera).
    fn other_scene() -> Vec<u8> {
        (0..W * H)
            .map(|i| (20 + ((i * 31 + i / W * 97) % 180)) as u8)
            .collect()
    }

    #[test]
    fn a_lighting_change_is_not_a_moved_camera() {
        // 5 fps, so a move needs 15 whole-view frames (MOVE_SECONDS = 3).
        let mut d = Detector::new(W, H, 5, &settings(Vec::new()));
        d.process(&picture(None, 0));
        // The same scene, much brighter, over and over: never a move.
        for _ in 0..40 {
            assert_eq!(
                d.process(&picture(None, 100)).moved,
                None,
                "brighter, not moved"
            );
        }
    }

    #[test]
    fn a_moved_camera_is_reported_once_after_it_lasts() {
        let mut d = Detector::new(W, H, 5, &settings(Vec::new()));
        d.process(&picture(None, 0));
        // A different scene appears and stays: nothing for the first frames,
        // then one Some(true) once it has lasted (15 frames at 5 fps), and no
        // more while it stays moved.
        let mut starts = 0;
        for i in 0..30 {
            match d.process(&other_scene()).moved {
                Some(true) => {
                    starts += 1;
                    assert!(i >= 14, "reported too early at frame {i}");
                }
                Some(false) => panic!("settled while still on the new scene"),
                None => {}
            }
        }
        assert_eq!(starts, 1, "a move is reported exactly once");
    }

    #[test]
    fn a_moved_camera_clears_when_the_old_view_comes_back() {
        let mut d = Detector::new(W, H, 5, &settings(Vec::new()));
        d.process(&picture(None, 0));
        for _ in 0..20 {
            d.process(&other_scene());
        }
        // The camera is back to its first view: the move state clears once.
        let mut cleared = 0;
        for _ in 0..20 {
            if d.process(&picture(None, 0)).moved == Some(false) {
                cleared += 1;
            }
        }
        assert_eq!(cleared, 1, "the move clears exactly once");
    }

    #[test]
    fn a_passing_object_then_a_settled_view_is_not_a_move() {
        let mut d = Detector::new(W, H, 5, &settings(Vec::new()));
        d.process(&picture(None, 0));
        // A different scene for a few frames (a hand over the lens), under the
        // 15 needed, then the view settles back: no move reported at all.
        for _ in 0..10 {
            assert_eq!(d.process(&other_scene()).moved, None);
        }
        for _ in 0..20 {
            assert_eq!(d.process(&picture(None, 0)).moved, None, "settled, no move");
        }
    }

    #[test]
    fn zones_limit_where_motion_counts() {
        // Right half only.
        let right = MotionZone {
            name: "droite".into(),
            points: vec![[0.5, 0.0], [1.0, 0.0], [1.0, 1.0], [0.5, 1.0]],
            sensitivity: 50,
            objects: Vec::new(),
        };
        let mut d = Detector::new(W, H, 5, &settings(vec![right]));
        d.process(&picture(None, 0));
        assert!(!d.process(&picture(Some((10, 10)), 0)).motion, "left half");
        let a = d.process(&picture(Some((120, 40)), 0));
        assert!(a.motion);
        assert_eq!(a.zones, vec![0]);
    }

    #[test]
    fn privacy_masks_are_ignored() {
        // The left half is hidden: motion there does not count.
        let masked = MotionSettings {
            masks: vec![rustnvr_core::PrivacyMask {
                points: Vec::new(),
                name: "voisin".into(),
                rect: [0.0, 0.0, 0.5, 1.0],
            }],
            ..settings(Vec::new())
        };
        let mut d = Detector::new(W, H, 5, &masked);
        d.process(&picture(None, 0));
        assert!(
            !d.process(&picture(Some((10, 10)), 0)).motion,
            "masked half"
        );
        assert!(d.process(&picture(Some((120, 40)), 0)).motion);
    }

    #[test]
    fn ghost_of_an_object_that_left_fades_quickly() {
        let mut d = Detector::new(W, H, 5, &settings(Vec::new()));
        for _ in 0..5 {
            d.process(&picture(None, 0));
        }
        // An object stays 5 s (absorbed into the background), then leaves.
        for _ in 0..25 {
            d.process(&picture(Some((60, 30)), 0));
        }
        let ghost = (0..25)
            .take_while(|_| d.process(&picture(None, 0)).motion)
            .count();
        // About 1.6 s at 5 pictures/s (7 s with the slow background alone).
        assert!(ghost <= 9, "ghost lasted {ghost} pictures");
        // A moving object is still detected throughout.
        let moving = (0..10)
            .filter(|i| d.process(&picture(Some((10 + i * 12, 30)), 0)).motion)
            .count();
        assert!(moving >= 9, "{moving}");
    }
    #[test]
    fn sensitivity_maps_to_thresholds() {
        assert_eq!(pixel_threshold(1), 40);
        assert_eq!(pixel_threshold(100), 10);
        assert!(min_changed_ratio(100) < min_changed_ratio(50));
        assert!((min_changed_ratio(1) - 0.02).abs() < 1e-6);
    }
}
