//! Framed orthographic views for the diff: one camera resolved over several meshes, so they can be
//! compared pixel by pixel. Parsing and framing follow P1ayer-1's sculta fork (GPL-3.0-or-later);
//! the rasteriser here is a small flat-shaded one of our own, independent of the studio renderer.

use sculta_core::math::Vec3;
use sculta_core::PolyMesh;

struct Basis {
    right: Vec3,
    up: Vec3,
    fwd: Vec3,
}

/// `(u_min, u_max, v_min, v_max, d_min, d_max)` of the points in camera coordinates.
fn bounds(verts: &[Vec3], cam: &Basis) -> (f64, f64, f64, f64, f64, f64) {
    let mut b = (
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
    );
    for &p in verts {
        let (u, v, d) = (p.dot(cam.right), p.dot(cam.up), p.dot(cam.fwd));
        b = (b.0.min(u), b.1.max(u), b.2.min(v), b.3.max(v), b.4.min(d), b.5.max(d));
    }
    b
}

const FRAME_DEFAULT_DIR: Vec3 = Vec3 {
    x: -1.0,
    y: 1.0,
    z: -0.78,
};

/// Smallest / largest framed-view side in pixels.
const FRAME_MIN_PX: usize = 16;
const FRAME_MAX_PX: usize = 2048;

/// Request for a framed orthographic view. Unset fields are derived from the geometry:
/// `up` defaults to +Z (+Y when looking straight up or down), `target` to the centre of the
/// projected bounds, `width` to a fit of the whole model around `target`, and `px` to the
/// caller's default square size.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    /// View direction, from the camera toward the scene (need not be normalised).
    pub dir: Vec3,
    /// Approximate screen-up direction.
    pub up: Option<Vec3>,
    /// Model-space point placed at the image centre.
    pub target: Option<Vec3>,
    /// Horizontal extent of the image in model units (orthographic frame width).
    pub width: Option<f64>,
    /// Output size in pixels `(width, height)`, each clamped to `16..=2048`.
    pub px: Option<(usize, usize)>,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            dir: FRAME_DEFAULT_DIR,
            up: None,
            target: None,
            width: None,
            px: None,
        }
    }
}

/// True if a view string selects a framed view (`"frame ..."`).
pub fn is_frame_spec(view: &str) -> bool {
    let t = view.trim_start();
    match t.get(..5) {
        Some(head) if head.eq_ignore_ascii_case("frame") => {
            t.len() == 5 || t.as_bytes()[5].is_ascii_whitespace()
        }
        _ => false,
    }
}

/// View direction for a named preset (`front|back|right|left|top|bottom|iso`).
pub fn frame_preset_dir(name: &str) -> Option<Vec3> {
    Some(match name.to_ascii_lowercase().as_str() {
        "front" | "f" => Vec3::new(0.0, 1.0, 0.0),
        "back" | "b" => Vec3::new(0.0, -1.0, 0.0),
        "right" | "r" => Vec3::new(-1.0, 0.0, 0.0),
        "left" | "l" => Vec3::new(1.0, 0.0, 0.0),
        "top" | "t" => Vec3::new(0.0, 0.0, -1.0),
        "bottom" => Vec3::new(0.0, 0.0, 1.0),
        "iso" | "hero" => FRAME_DEFAULT_DIR,
        _ => return None,
    })
}

/// Parse `x,y,z` (optionally wrapped in `()` or `[]`) into a finite vector.
pub fn parse_frame_vec3(s: &str) -> Result<Vec3, String> {
    let t = s
        .trim()
        .trim_start_matches(['(', '['])
        .trim_end_matches([')', ']']);
    let parts: Vec<&str> = t.split(',').map(str::trim).collect();
    if parts.len() != 3 {
        return Err(format!("expected x,y,z but got '{s}'"));
    }
    let mut v = [0.0f64; 3];
    for (dst, p) in v.iter_mut().zip(&parts) {
        let x: f64 = p
            .parse()
            .map_err(|_| format!("invalid number '{p}' in '{s}'"))?;
        if !x.is_finite() {
            return Err(format!("non-finite number '{p}' in '{s}'"));
        }
        *dst = x;
    }
    Ok(Vec3::new(v[0], v[1], v[2]))
}

/// Parse a pixel size: `N` (square) or `WxH`.
pub fn parse_frame_px(s: &str) -> Result<(usize, usize), String> {
    let lower = s.trim().to_ascii_lowercase();
    let parse = |p: &str| -> Result<usize, String> {
        p.trim()
            .parse::<usize>()
            .ok()
            .filter(|&n| n > 0)
            .ok_or_else(|| format!("invalid pixel size '{s}' (expected N or WxH)"))
    };
    match lower.split_once('x') {
        Some((w, h)) => Ok((parse(w)?, parse(h)?)),
        None => {
            let n = parse(&lower)?;
            Ok((n, n))
        }
    }
}

impl Frame {
    /// Parse a framed-view string: `frame [dir=NAME|x,y,z] [target=x,y,z] [width=W] [up=x,y,z] [px=N|WxH]`.
    ///
    /// `dir` is the direction the camera looks along (camera -> scene) or one of the presets
    /// `front|back|right|left|top|bottom|iso` (default `iso`). Aliases: `at=` for `target=`,
    /// `w=` for `width=`, `size=` for `px=`.
    pub fn parse(spec: &str) -> Result<Self, String> {
        let mut toks = spec.split_whitespace();
        match toks.next() {
            Some(t) if t.eq_ignore_ascii_case("frame") => {}
            _ => return Err(format!("framed view must start with 'frame', got '{spec}'")),
        }
        let mut f = Frame::default();
        for tok in toks {
            let (k, v) = tok
                .split_once('=')
                .ok_or_else(|| format!("framed view: expected key=value, got '{tok}'"))?;
            let err = |e: String| format!("framed view {k}=: {e}");
            match k.to_ascii_lowercase().as_str() {
                "dir" => {
                    f.dir = match frame_preset_dir(v) {
                        Some(d) => d,
                        None => parse_frame_vec3(v).map_err(err)?,
                    }
                }
                "up" => f.up = Some(parse_frame_vec3(v).map_err(err)?),
                "target" | "at" => f.target = Some(parse_frame_vec3(v).map_err(err)?),
                "width" | "w" => {
                    let w: f64 = v
                        .parse()
                        .map_err(|_| err(format!("invalid number '{v}'")))?;
                    f.width = Some(w);
                }
                "px" | "size" => f.px = Some(parse_frame_px(v).map_err(err)?),
                other => {
                    return Err(format!(
                        "framed view: unknown key '{other}' (expected dir|target|width|up|px)"
                    ))
                }
            }
        }
        if f.dir.len_sq() < 1e-18 {
            return Err("framed view: dir must be a non-zero vector".into());
        }
        if let Some(w) = f.width {
            if !(w.is_finite() && w > 0.0) {
                return Err(format!(
                    "framed view: width must be a positive number, got {w}"
                ));
            }
        }
        if f.up.is_some_and(|u| u.len_sq() < 1e-18) {
            return Err("framed view: up must be a non-zero vector".into());
        }
        Ok(f)
    }
}

/// A resolved framed-view camera: orthonormal basis, image centre, scale and depth range.
/// The same camera can render several meshes with identical framing (e.g. before/after diffs).
#[derive(Clone, Debug, PartialEq)]
pub struct FrameCamera {
    /// Screen-right direction (unit).
    pub right: Vec3,
    /// Screen-up direction (unit).
    pub up: Vec3,
    /// View direction, camera -> scene (unit).
    pub fwd: Vec3,
    /// Model-space point at the image centre.
    pub target: Vec3,
    /// Pixels per model unit.
    pub px_per_unit: f64,
    /// Image width in pixels.
    pub width: usize,
    /// Image height in pixels.
    pub height: usize,
    /// Nearest depth (along `fwd`) of the framed geometry.
    pub d_min: f64,
    /// Depth range of the framed geometry (`> 0`).
    pub d_span: f64,
}

impl FrameCamera {
    /// Horizontal extent of the image in model units.
    pub fn frame_width(&self) -> f64 {
        self.width as f64 / self.px_per_unit
    }

    /// Vertical extent of the image in model units.
    pub fn frame_height(&self) -> f64 {
        self.height as f64 / self.px_per_unit
    }

    /// Model-space point seen at pixel coordinates `(x, y)` (use `px + 0.5` for pixel centres)
    /// at `depth` model units along the view direction.
    pub fn pixel_to_world(&self, x: f64, y: f64, depth: f64) -> Vec3 {
        let u = self.target.dot(self.right) + (x - 0.5 * self.width as f64) / self.px_per_unit;
        let v = self.target.dot(self.up) - (y - 0.5 * self.height as f64) / self.px_per_unit;
        self.right * u + self.up * v + self.fwd * depth
    }

    /// Pixel coordinates `(x, y)` of a model-space point.
    pub fn world_to_pixel(&self, p: Vec3) -> (f64, f64) {
        let d = p - self.target;
        (
            0.5 * self.width as f64 + d.dot(self.right) * self.px_per_unit,
            0.5 * self.height as f64 - d.dot(self.up) * self.px_per_unit,
        )
    }

    /// One-line description (`dir=[..] up=[..] target=[..] width=.. height=.. px=WxH scale=..px/unit`),
    /// e.g. for echoing the resolved camera back to an agent.
    pub fn describe(&self) -> String {
        let v = |p: Vec3| format!("[{:.4},{:.4},{:.4}]", p.x, p.y, p.z);
        format!(
            "dir={} up={} target={} width={:.4} height={:.4} px={}x{} scale={:.2}px/unit",
            v(self.fwd),
            v(self.up),
            v(self.target),
            self.frame_width(),
            self.frame_height(),
            self.width,
            self.height,
            self.px_per_unit
        )
    }
}

/// Resolve a [`Frame`] against the union of `meshes` (empty meshes are ignored), using
/// `default_size` for a square image when `frame.px` is unset.
pub fn resolve_frame(
    frame: &Frame,
    meshes: &[&PolyMesh],
    default_size: usize,
) -> Result<FrameCamera, String> {
    let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
    let dir = frame.dir;
    if !finite(dir) || dir.len_sq() < 1e-18 {
        return Err("framed view: dir must be a finite, non-zero vector".into());
    }
    let dn = dir.normalized();
    let up = match frame.up {
        Some(u) => {
            if !finite(u) || u.len_sq() < 1e-18 {
                return Err("framed view: up must be a finite, non-zero vector".into());
            }
            u
        }
        None if dn.z.abs() > 0.99 => Vec3::Y,
        None => Vec3::Z,
    };
    if dn.cross(up.normalized()).len_sq() < 1e-8 {
        return Err("framed view: up must not be parallel to dir".into());
    }
    let fwd = dir.normalized();
    let right = fwd.cross(up.normalized()).normalized();
    let cam = Basis {
        right,
        up: right.cross(fwd),
        fwd,
    };

    let mut b = (
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
    );
    let mut any = false;
    for m in meshes {
        if m.faces.is_empty() || m.verts.is_empty() {
            continue;
        }
        any = true;
        let mb = bounds(&m.verts, &cam);
        b = (
            b.0.min(mb.0),
            b.1.max(mb.1),
            b.2.min(mb.2),
            b.3.max(mb.3),
            b.4.min(mb.4),
            b.5.max(mb.5),
        );
    }
    if !any {
        return Err("cannot render empty mesh".into());
    }
    let (u_min, u_max, v_min, v_max, d_min, d_max) = b;

    let (w, h) = frame.px.unwrap_or((default_size, default_size));
    let (w, h) = (
        w.clamp(FRAME_MIN_PX, FRAME_MAX_PX),
        h.clamp(FRAME_MIN_PX, FRAME_MAX_PX),
    );
    let (tu, tv, td) = match frame.target {
        Some(t) => {
            if !finite(t) {
                return Err("framed view: target must be finite".into());
            }
            (t.dot(cam.right), t.dot(cam.up), t.dot(cam.fwd))
        }
        None => (
            0.5 * (u_min + u_max),
            0.5 * (v_min + v_max),
            0.5 * (d_min + d_max),
        ),
    };
    let scale = match frame.width {
        Some(fw) => {
            if !(fw.is_finite() && fw > 0.0) {
                return Err(format!(
                    "framed view: width must be a positive number, got {fw}"
                ));
            }
            w as f64 / fw
        }
        None => {
            let hu = (u_max - tu).max(tu - u_min).max(5e-5);
            let hv = (v_max - tv).max(tv - v_min).max(5e-5);
            (0.86 * w as f64 / (2.0 * hu)).min(0.86 * h as f64 / (2.0 * hv))
        }
    };
    Ok(FrameCamera {
        right: cam.right,
        up: cam.up,
        fwd: cam.fwd,
        target: cam.right * tu + cam.up * tv + cam.fwd * td,
        px_per_unit: scale,
        width: w,
        height: h,
        d_min,
        d_span: (d_max - d_min).max(1e-4),
    })
}

/// Depth (distance along `cam.fwd`, `INFINITY` = background) and flat-shaded colour per pixel.
/// All faces are drawn, no back-face culling.
fn rasterize(mesh: &PolyMesh, cam: &FrameCamera) -> (Vec<f32>, Vec<u8>) {
    let (w, h) = (cam.width, cam.height);
    let mut depth = vec![f32::INFINITY; w * h];
    let mut rgb = vec![246u8; w * h * 3];
    let light = (cam.up * 0.6 + cam.right * 0.35 - cam.fwd).normalized();
    for fi in 0..mesh.faces.len() {
        let shade = 70.0 + 150.0 * mesh.face_normal(fi).dot(light).abs().min(1.0);
        let shade = shade as u8;
        for tri in mesh.triangulate_face(fi) {
            let p = tri.map(|i| {
                let v = mesh.verts[i];
                let (x, y) = cam.world_to_pixel(v);
                (x, y, v.dot(cam.fwd))
            });
            let area = (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[2].0 - p[0].0) * (p[1].1 - p[0].1);
            if area.abs() < 1e-12 {
                continue;
            }
            let lo_x = p[0].0.min(p[1].0).min(p[2].0).floor().max(0.0) as usize;
            let hi_x = p[0].0.max(p[1].0).max(p[2].0).ceil().clamp(0.0, w as f64) as usize;
            let lo_y = p[0].1.min(p[1].1).min(p[2].1).floor().max(0.0) as usize;
            let hi_y = p[0].1.max(p[1].1).max(p[2].1).ceil().clamp(0.0, h as f64) as usize;
            for y in lo_y..hi_y {
                for x in lo_x..hi_x {
                    let (cx, cy) = (x as f64 + 0.5, y as f64 + 0.5);
                    let edge = |a: (f64, f64, f64), b: (f64, f64, f64)| {
                        ((b.0 - a.0) * (cy - a.1) - (b.1 - a.1) * (cx - a.0)) / area
                    };
                    let (w0, w1, w2) = (edge(p[1], p[2]), edge(p[2], p[0]), edge(p[0], p[1]));
                    if w0 < -1e-9 || w1 < -1e-9 || w2 < -1e-9 {
                        continue;
                    }
                    let d = (w0 * p[0].2 + w1 * p[1].2 + w2 * p[2].2) as f32;
                    let i = y * w + x;
                    if d < depth[i] {
                        depth[i] = d;
                        rgb[i * 3..i * 3 + 3].fill(shade);
                    }
                }
            }
        }
    }
    (depth, rgb)
}

/// Depth pass through a framed camera.
pub fn render_framed_depth(mesh: &PolyMesh, cam: &FrameCamera) -> Vec<f32> {
    rasterize(mesh, cam).0
}

/// Flat-shaded RGB8 render through a framed camera.
pub fn render_framed_rgb(mesh: &PolyMesh, cam: &FrameCamera) -> Result<Vec<u8>, String> {
    Ok(rasterize(mesh, cam).1)
}
