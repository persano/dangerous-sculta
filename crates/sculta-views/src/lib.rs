//! sculta-views: opt-in agent feedback views for Sculta (excluded from `default-members`,
//! so it adds 0 bytes to the core `sculta` / `sculta-mcp` binaries).
//!
//! **Diff view:** render a *before* and an *after* mesh through one shared framed camera
//! (see [`framed::Frame`]), compare their depth buffers, and mark where the
//! visible geometry changed: green where surface was added (new or nearer), red where it
//! was removed (gone or now farther away). A one-line summary gives the changed pixel
//! fraction and the model-space bounding box of the change, so "a part silently vanished
//! or moved" is caught without looking at the picture.

pub mod cli;
pub mod framed;

use sculta_core::math::Vec3;
use framed::{render_framed_depth, render_framed_rgb, resolve_frame, Frame, FrameCamera};
use sculta_core::PolyMesh;

/// Overlay colour for added (new or nearer) surface.
pub const ADDED_RGB: [u8; 3] = [24, 170, 60];
/// Overlay colour for removed (gone or farther) surface.
pub const REMOVED_RGB: [u8; 3] = [222, 40, 40];

/// Per-pixel change class of a diff.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// Same visible surface (or background) in both.
    Same,
    /// Surface only in *after*, or nearer to the camera than in *before*.
    Added,
    /// Surface only in *before*, or nearer to the camera than in *after*.
    Removed,
}

/// Options for [`diff_meshes`].
#[derive(Clone, Debug, Default)]
pub struct DiffOptions {
    /// Depth tolerance in model units; differences up to this are ignored.
    /// Default: the footprint of one pixel (`1 / px_per_unit`).
    pub tol: Option<f64>,
}

/// Axis-aligned model-space box.
pub type Bbox = (Vec3, Vec3);

/// Result of a diff: classes per pixel, counts, change boxes and the three images.
#[derive(Clone, Debug)]
pub struct DiffResult {
    /// The shared camera both meshes were rendered with.
    pub camera: FrameCamera,
    /// Depth tolerance used (model units).
    pub tol: f64,
    /// Per-pixel class, row-major, `width * height`.
    pub classes: Vec<Change>,
    /// Pixels classed as added.
    pub added_px: usize,
    /// Pixels classed as removed.
    pub removed_px: usize,
    /// Pixels covered by geometry in *before* or *after*.
    pub silhouette_px: usize,
    /// Changed pixels dropped as isolated single-pixel speckle.
    pub speckle_px: usize,
    /// Model-space box of all changed surface points (`None` if nothing changed).
    pub bbox: Option<Bbox>,
    /// Model-space box of added surface points.
    pub added_bbox: Option<Bbox>,
    /// Model-space box of removed surface points.
    pub removed_bbox: Option<Bbox>,
    /// Studio render of *before* (RGB8).
    pub before_rgb: Vec<u8>,
    /// Studio render of *after* (RGB8).
    pub after_rgb: Vec<u8>,
    /// Diff image (RGB8): washed-out *after* with green/red change overlays.
    pub diff_rgb: Vec<u8>,
}

fn grow(b: &mut Option<Bbox>, p: Vec3) {
    *b = Some(match *b {
        None => (p, p),
        Some((lo, hi)) => (
            Vec3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z)),
            Vec3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z)),
        ),
    });
}

fn fmt_bbox(b: &Bbox) -> String {
    let (lo, hi) = b;
    format!(
        "bbox=[{:.4},{:.4},{:.4}]..[{:.4},{:.4},{:.4}] size=[{:.4},{:.4},{:.4}]",
        lo.x,
        lo.y,
        lo.z,
        hi.x,
        hi.y,
        hi.z,
        hi.x - lo.x,
        hi.y - lo.y,
        hi.z - lo.z
    )
}

fn bbox_json(b: &Option<Bbox>) -> serde_json::Value {
    match b {
        None => serde_json::Value::Null,
        Some((lo, hi)) => serde_json::json!({
            "min": [lo.x, lo.y, lo.z],
            "max": [hi.x, hi.y, hi.z],
        }),
    }
}

impl DiffResult {
    /// Image width in pixels.
    pub fn width(&self) -> usize {
        self.camera.width
    }

    /// Image height in pixels.
    pub fn height(&self) -> usize {
        self.camera.height
    }

    /// Total pixels in the image.
    pub fn total_px(&self) -> usize {
        self.camera.width * self.camera.height
    }

    /// Added + removed pixels.
    pub fn changed_px(&self) -> usize {
        self.added_px + self.removed_px
    }

    /// One-line text summary, e.g.
    /// `diff: changed 1.23% of image (added 0.40%, removed 0.83%; 3224 px, 9.1% of silhouette) bbox=[..]..[..] size=[..] tol=0.0016`.
    pub fn summary_line(&self) -> String {
        let total = self.total_px().max(1) as f64;
        let pct = |n: usize| 100.0 * n as f64 / total;
        match &self.bbox {
            None => format!(
                "diff: no visible change (0 of {} px; tol={:.4})",
                self.total_px(),
                self.tol
            ),
            Some(b) => format!(
                "diff: changed {:.2}% of image (added {:.2}%, removed {:.2}%; {} px, {:.1}% of silhouette) {} tol={:.4}",
                pct(self.changed_px()),
                pct(self.added_px),
                pct(self.removed_px),
                self.changed_px(),
                100.0 * self.changed_px() as f64 / self.silhouette_px.max(1) as f64,
                fmt_bbox(b),
                self.tol
            ),
        }
    }

    /// Machine-readable summary (no pixel data).
    pub fn to_json(&self) -> serde_json::Value {
        let total = self.total_px().max(1) as f64;
        serde_json::json!({
            "frame": self.camera.describe(),
            "width": self.width(),
            "height": self.height(),
            "tol": self.tol,
            "total_px": self.total_px(),
            "silhouette_px": self.silhouette_px,
            "changed_px": self.changed_px(),
            "added_px": self.added_px,
            "removed_px": self.removed_px,
            "speckle_px": self.speckle_px,
            "changed_frac": self.changed_px() as f64 / total,
            "added_frac": self.added_px as f64 / total,
            "removed_frac": self.removed_px as f64 / total,
            "bbox": bbox_json(&self.bbox),
            "added_bbox": bbox_json(&self.added_bbox),
            "removed_bbox": bbox_json(&self.removed_bbox),
            "text": self.summary_line(),
        })
    }

    /// Side-by-side sheet `before | after | diff` with 4 px gutters: `(width, height, rgb)`.
    pub fn sheet_rgb(&self) -> (usize, usize, Vec<u8>) {
        const GUTTER: usize = 4;
        let (w, h) = (self.width(), self.height());
        let sw = 3 * w + 2 * GUTTER;
        let mut out = vec![255u8; sw * h * 3];
        for (k, img) in [&self.before_rgb, &self.after_rgb, &self.diff_rgb]
            .iter()
            .enumerate()
        {
            let x0 = k * (w + GUTTER);
            for y in 0..h {
                let dst = (y * sw + x0) * 3;
                out[dst..dst + w * 3].copy_from_slice(&img[y * w * 3..(y + 1) * w * 3]);
            }
        }
        (sw, h, out)
    }
}

/// Classify one pixel from the *before* depth `a` and *after* depth `b`
/// (`INFINITY` = background) with depth tolerance `tol`.
pub fn classify(a: f32, b: f32, tol: f64) -> Change {
    let (ca, cb) = (a.is_finite(), b.is_finite());
    if cb && (!ca || (b as f64) < a as f64 - tol) {
        Change::Added
    } else if ca && (!cb || (a as f64) < b as f64 - tol) {
        Change::Removed
    } else {
        Change::Same
    }
}

/// Render `before` and `after` through one camera resolved from `frame` over **both**
/// meshes (so auto-framing is shared), and compute the diff. Either mesh may be empty
/// (everything visible in the other counts as added / removed), but not both.
pub fn diff_meshes(
    before: &PolyMesh,
    after: &PolyMesh,
    frame: &Frame,
    default_size: usize,
    opts: &DiffOptions,
) -> Result<DiffResult, String> {
    let camera = resolve_frame(frame, &[before, after], default_size)?;
    let tol = match opts.tol {
        Some(t) if t.is_finite() && t >= 0.0 => t,
        Some(t) => {
            return Err(format!(
                "diff tolerance must be a non-negative number, got {t}"
            ))
        }
        None => 1.0 / camera.px_per_unit,
    };
    let (w, h) = (camera.width, camera.height);
    let da = render_framed_depth(before, &camera);
    let db = render_framed_depth(after, &camera);

    let mut classes: Vec<Change> = da
        .iter()
        .zip(&db)
        .map(|(&a, &b)| classify(a, b, tol))
        .collect();
    let silhouette_px = da
        .iter()
        .zip(&db)
        .filter(|(a, b)| a.is_finite() || b.is_finite())
        .count();

    // Drop isolated single changed pixels (edge-rule noise where two tessellations of the
    // same surface meet); real changes are at least two pixels across.
    let mut speckle_px = 0usize;
    let snapshot = classes.clone();
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if snapshot[i] == Change::Same {
                continue;
            }
            let changed = |xx: usize, yy: usize| snapshot[yy * w + xx] != Change::Same;
            let has_neighbour = (x > 0 && changed(x - 1, y))
                || (x + 1 < w && changed(x + 1, y))
                || (y > 0 && changed(x, y - 1))
                || (y + 1 < h && changed(x, y + 1));
            if !has_neighbour {
                classes[i] = Change::Same;
                speckle_px += 1;
            }
        }
    }

    let (mut added_px, mut removed_px) = (0usize, 0usize);
    let (mut bbox, mut added_bbox, mut removed_bbox) = (None, None, None);
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
            match classes[i] {
                Change::Same => {}
                Change::Added => {
                    added_px += 1;
                    let p = camera.pixel_to_world(px, py, db[i] as f64);
                    grow(&mut added_bbox, p);
                    grow(&mut bbox, p);
                }
                Change::Removed => {
                    removed_px += 1;
                    let p = camera.pixel_to_world(px, py, da[i] as f64);
                    grow(&mut removed_bbox, p);
                    grow(&mut bbox, p);
                }
            }
        }
    }

    let render_or_blank = |m: &PolyMesh| -> Result<Vec<u8>, String> {
        if m.faces.is_empty() || m.verts.is_empty() {
            Ok(vec![246u8; w * h * 3])
        } else {
            render_framed_rgb(m, &camera)
        }
    };
    let before_rgb = render_or_blank(before)?;
    let after_rgb = render_or_blank(after)?;

    // Washed-out grey copy of the after render, with solid-ish change overlays.
    let mut diff_rgb = vec![0u8; w * h * 3];
    for (i, class) in classes.iter().enumerate() {
        let s = &after_rgb[i * 3..i * 3 + 3];
        let grey = 0.30 * s[0] as f32 + 0.59 * s[1] as f32 + 0.11 * s[2] as f32;
        let base = 0.45 * grey + 0.55 * 255.0;
        let px = match class {
            Change::Same => [base; 3],
            Change::Added => ADDED_RGB.map(|c| 0.85 * c as f32 + 0.15 * base),
            Change::Removed => REMOVED_RGB.map(|c| 0.85 * c as f32 + 0.15 * base),
        };
        for (dst, v) in diff_rgb[i * 3..i * 3 + 3].iter_mut().zip(px) {
            *dst = v.round().clamp(0.0, 255.0) as u8;
        }
    }

    Ok(DiffResult {
        camera,
        tol,
        classes,
        added_px,
        removed_px,
        silhouette_px,
        speckle_px,
        bbox,
        added_bbox,
        removed_bbox,
        before_rgb,
        after_rgb,
        diff_rgb,
    })
}
