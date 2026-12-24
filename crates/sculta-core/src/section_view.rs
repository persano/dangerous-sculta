//! Section-cut views: slice parts with a plane and draw the cross-section as a PNG.
//!
//! - [`PlaneSpec`] parses `z=0.25`, `x` (mid-plane), or an arbitrary `nx,ny,nz@offset`
//!   (offset along the unit normal, the same convention as `bisect`).
//! - [`cut_parts`] slices each part exactly (crossing points keyed by mesh edge, so loops chain
//!   topologically) and reports area / perimeter / loop count / bounds per part.
//! - [`render_section_png`] draws filled material in a distinct colour per part, dark outlines,
//!   a labelled 1-2-5 grid, a scale bar, and a header with the plane, area and bounding box.
//! - [`render_cutaway_png`] clips each part at the plane with the exact watertight `bisect`, colours
//!   the new cap faces in the same part colours, and renders a studio view of what remains.

use crate::math::{Aabb, Vec3};
use crate::mesh::{Material, PolyMesh};
use crate::units::Unit;
use crate::view_util::{fmt_num, mix_rgb, nice_step, part_color, scale_rgb, text_width, Canvas};
use serde::Serialize;
use std::collections::BTreeMap;

/// A cutting plane as written by the user, before mid-plane offsets are resolved.
#[derive(Debug, Clone, PartialEq)]
pub enum PlaneSpec {
    /// `x|y|z[=offset]`; no offset means the middle of the parts' bounding box.
    Axis { axis: char, offset: Option<f64> },
    /// `nx,ny,nz@offset` with the offset measured along the normalized normal.
    Normal { normal: Vec3, offset: f64 },
}

impl PlaneSpec {
    pub fn parse(s: &str) -> Result<Self, String> {
        let t = s.trim().to_ascii_lowercase();
        let err = || {
            format!("invalid section plane '{s}' (expected x|y|z[=OFFSET] or NX,NY,NZ@OFFSET, e.g. z=0.25 or 1,1,0@0.3)")
        };
        if let Some((n, off)) = t.split_once('@') {
            let comps: Vec<f64> = n
                .split(',')
                .map(|c| c.trim().parse::<f64>())
                .collect::<Result<_, _>>()
                .map_err(|_| err())?;
            let offset: f64 = off.trim().parse().map_err(|_| err())?;
            if comps.len() != 3 || !offset.is_finite() || comps.iter().any(|c| !c.is_finite()) {
                return Err(err());
            }
            let normal = Vec3::new(comps[0], comps[1], comps[2]);
            if normal.len_sq() < 1e-18 {
                return Err(format!("section plane '{s}': normal cannot be zero"));
            }
            return Ok(Self::Normal {
                normal: normal.normalized(),
                offset,
            });
        }
        let (axis_s, off_s) = match t.split_once('=') {
            Some((a, o)) => (a.trim(), Some(o.trim())),
            None => (t.as_str(), None),
        };
        let axis = match axis_s {
            "x" => 'x',
            "y" => 'y',
            "z" => 'z',
            _ => return Err(err()),
        };
        let offset = match off_s {
            None | Some("mid") | Some("") => None,
            Some(o) => {
                let v: f64 = o.parse().map_err(|_| err())?;
                if !v.is_finite() {
                    return Err(err());
                }
                Some(v)
            }
        };
        Ok(Self::Axis { axis, offset })
    }

    /// Resolve against the bounding box of the parts being cut (for mid-plane offsets).
    pub fn resolve(&self, bbox: &Aabb) -> SectionPlane {
        match *self {
            Self::Axis { axis, offset } => {
                let (normal, u, v, un, vn, lo, hi) = match axis {
                    'x' => (Vec3::X, Vec3::Y, Vec3::Z, "y", "z", bbox.min.x, bbox.max.x),
                    'y' => (Vec3::Y, Vec3::X, Vec3::Z, "x", "z", bbox.min.y, bbox.max.y),
                    _ => (Vec3::Z, Vec3::X, Vec3::Y, "x", "y", bbox.min.z, bbox.max.z),
                };
                let off = offset.unwrap_or(if lo.is_finite() && hi.is_finite() {
                    0.5 * (lo + hi)
                } else {
                    0.0
                });
                SectionPlane {
                    label: format!("{axis}={}", trim_num(off)),
                    normal,
                    offset: off,
                    u,
                    v,
                    u_name: un.to_string(),
                    v_name: vn.to_string(),
                }
            }
            Self::Normal { normal, offset } => {
                let up = if normal.z.abs() > 0.9 {
                    Vec3::Y
                } else {
                    Vec3::Z
                };
                let v = (up - normal * up.dot(normal)).normalized();
                let u = v.cross(normal).normalized();
                SectionPlane {
                    label: format!(
                        "n=({},{},{})@{}",
                        trim_num(normal.x),
                        trim_num(normal.y),
                        trim_num(normal.z),
                        trim_num(offset)
                    ),
                    normal,
                    offset,
                    u,
                    v,
                    u_name: "u".into(),
                    v_name: "v".into(),
                }
            }
        }
    }
}

fn trim_num(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    if s == "-0" || s.is_empty() {
        "0".into()
    } else {
        s
    }
}

/// A resolved plane `normal . p = offset` with a right-handed drawing basis (`u x v = normal`,
/// so the drawing is seen from the `+normal` side, except axis planes which reuse the studio
/// views: `z` = TOP, `y` = FRONT (seen from -y), `x` = RIGHT).
#[derive(Debug, Clone, Serialize)]
pub struct SectionPlane {
    pub label: String,
    #[serde(skip)]
    pub normal: Vec3,
    pub offset: f64,
    #[serde(skip)]
    pub u: Vec3,
    #[serde(skip)]
    pub v: Vec3,
    pub u_name: String,
    pub v_name: String,
}

/// Cross-section of one part.
#[derive(Debug, Clone, Serialize)]
pub struct PartSection {
    pub name: String,
    pub area: f64,
    pub perimeter: f64,
    pub loops: usize,
    pub min: [f64; 2],
    pub max: [f64; 2],
    /// Oriented segments in plane coordinates, material on the left.
    #[serde(skip)]
    pub segs: Vec<[[f64; 2]; 2]>,
    /// Index into the palette (stable per part order, also for parts the plane misses).
    pub color_index: usize,
}

/// Result of cutting a set of parts with one plane.
#[derive(Debug, Clone, Serialize)]
pub struct SectionCut {
    pub plane: SectionPlane,
    pub unit: String,
    pub parts: Vec<PartSection>,
    /// Parts the plane does not cut, with their extent along the plane normal.
    pub missed: Vec<(String, f64, f64)>,
}

impl SectionCut {
    pub fn total_area(&self) -> f64 {
        self.parts.iter().map(|p| p.area).sum()
    }

    pub fn bounds(&self) -> Option<([f64; 2], [f64; 2])> {
        let mut it = self.parts.iter();
        let first = it.next()?;
        let (mut lo, mut hi) = (first.min, first.max);
        for p in it {
            lo = [lo[0].min(p.min[0]), lo[1].min(p.min[1])];
            hi = [hi[0].max(p.max[0]), hi[1].max(p.max[1])];
        }
        Some((lo, hi))
    }

    /// Compact text report (one header line plus one line per part).
    pub fn summary(&self) -> String {
        let pl = &self.plane;
        let (un, vn) = (&pl.u_name, &pl.v_name);
        let mut out = String::new();
        if let Some((lo, hi)) = self.bounds() {
            let loops: usize = self.parts.iter().map(|p| p.loops).sum();
            let perim: f64 = self.parts.iter().map(|p| p.perimeter).sum();
            out.push_str(&format!(
                "section {} ({}; unit {}): parts={} loops={} area={:.4} perim={:.4} {un}=[{:.3},{:.3}] {vn}=[{:.3},{:.3}] size=[{:.3},{:.3}]",
                pl.label,
                self.view_note(),
                self.unit,
                self.parts.len(),
                loops,
                self.total_area(),
                perim,
                lo[0],
                hi[0],
                lo[1],
                hi[1],
                hi[0] - lo[0],
                hi[1] - lo[1],
            ));
            for p in &self.parts {
                out.push_str(&format!(
                    "\n- {}: loops={} area={:.4} perim={:.4} {un}=[{:.3},{:.3}] {vn}=[{:.3},{:.3}]",
                    p.name, p.loops, p.area, p.perimeter, p.min[0], p.max[0], p.min[1], p.max[1]
                ));
            }
        } else {
            out.push_str(&format!("section {}: cuts no part", pl.label));
        }
        if !self.missed.is_empty() {
            let list: Vec<String> = self
                .missed
                .iter()
                .map(|(n, lo, hi)| format!("{n} ({:.3}..{:.3})", lo, hi))
                .collect();
            out.push_str(&format!(
                "\nnot cut (extent along normal): {}",
                list.join(", ")
            ));
        }
        out
    }

    fn view_note(&self) -> String {
        let pl = &self.plane;
        let side = pl.u.cross(pl.v);
        format!(
            "seen from {}; right=+{} up=+{}",
            axis_word(side),
            pl.u_name,
            pl.v_name
        )
    }
}

fn axis_word(d: Vec3) -> String {
    for (a, n) in [(Vec3::X, "x"), (Vec3::Y, "y"), (Vec3::Z, "z")] {
        if d.dot(a) > 0.999 {
            return format!("+{n}");
        }
        if d.dot(a) < -0.999 {
            return format!("-{n}");
        }
    }
    let f = |x: f64| {
        let s = format!("{x:.3}");
        if s == "-0.000" {
            "0.000".to_string()
        } else {
            s
        }
    };
    format!("({},{},{})", f(d.x), f(d.y), f(d.z))
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Vert(usize),
    Edge(usize, usize),
}

/// Exact planar section of one mesh. Returns `None` when the plane misses it.
pub fn cut_mesh(
    name: &str,
    mesh: &PolyMesh,
    plane: &SectionPlane,
    color_index: usize,
) -> Option<PartSection> {
    let n = plane.normal;
    let dist: Vec<f64> = mesh.verts.iter().map(|p| p.dot(n) - plane.offset).collect();
    let to2 = |p: Vec3| [p.dot(plane.u), p.dot(plane.v)];
    let mut segs: Vec<[[f64; 2]; 2]> = Vec::new();
    let mut keys: Vec<[Key; 2]> = Vec::new();
    // Crossings at the same point (a vertex a rounding error off the plane): no segment, still joined.
    let mut joins: Vec<[Key; 2]> = Vec::new();
    for fi in 0..mesh.faces.len() {
        let fnorm = mesh.face_normal(fi);
        let n2 = [fnorm.dot(plane.u), fnorm.dot(plane.v)];
        for tri in mesh.triangulate_face(fi) {
            // Half-open classification (d >= 0 is "above") so faces lying in the plane never
            // produce duplicate segments; the same rule as `section_z`.
            let above = [
                dist[tri[0]] >= 0.0,
                dist[tri[1]] >= 0.0,
                dist[tri[2]] >= 0.0,
            ];
            let cnt = above.iter().filter(|&&b| b).count();
            if cnt == 0 || cnt == 3 {
                continue;
            }
            let mut pts = [[0.0f64; 2]; 2];
            let mut ks = [Key::Vert(0); 2];
            let mut k = 0;
            for i in 0..3 {
                let j = (i + 1) % 3;
                if above[i] == above[j] || k >= 2 {
                    continue;
                }
                let (a, b) = if tri[i] < tri[j] {
                    (tri[i], tri[j])
                } else {
                    (tri[j], tri[i])
                };
                let (da, db) = (dist[a], dist[b]);
                if da == 0.0 {
                    pts[k] = to2(mesh.verts[a]);
                    ks[k] = Key::Vert(a);
                } else if db == 0.0 {
                    pts[k] = to2(mesh.verts[b]);
                    ks[k] = Key::Vert(b);
                } else {
                    let t = da / (da - db);
                    pts[k] = to2(mesh.verts[a].lerp(mesh.verts[b], t));
                    ks[k] = Key::Edge(a, b);
                }
                k += 1;
            }
            if k != 2 || ks[0] == ks[1] {
                continue;
            }
            let (dx, dy) = (pts[1][0] - pts[0][0], pts[1][1] - pts[0][1]);
            if dx * dx + dy * dy <= 1e-24 {
                joins.push(ks);
                continue;
            }
            // Material on the left: the segment's right-hand normal (dy, -dx) points outward.
            if dy * n2[0] - dx * n2[1] >= 0.0 {
                segs.push([pts[0], pts[1]]);
                keys.push(ks);
            } else {
                segs.push([pts[1], pts[0]]);
                keys.push([ks[1], ks[0]]);
            }
        }
    }
    if segs.is_empty() {
        return None;
    }
    let mut area2 = 0.0;
    let mut perim = 0.0;
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for s in &segs {
        area2 += s[0][0] * s[1][1] - s[1][0] * s[0][1];
        perim += (s[1][0] - s[0][0]).hypot(s[1][1] - s[0][1]);
        for p in s {
            lo = [lo[0].min(p[0]), lo[1].min(p[1])];
            hi = [hi[0].max(p[0]), hi[1].max(p[1])];
        }
    }
    // Loops = connected components of the crossing-point graph.
    let mut ids: BTreeMap<Key, usize> = BTreeMap::new();
    for ks in keys.iter().chain(&joins) {
        for k in ks {
            let next = ids.len();
            ids.entry(*k).or_insert(next);
        }
    }
    let mut parent: Vec<usize> = (0..ids.len()).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    for ks in keys.iter().chain(&joins) {
        let a = find(&mut parent, ids[&ks[0]]);
        let b = find(&mut parent, ids[&ks[1]]);
        if a != b {
            parent[a.max(b)] = a.min(b);
        }
    }
    let loops = (0..parent.len())
        .filter(|&i| find(&mut parent, i) == i)
        .count();
    Some(PartSection {
        name: name.to_string(),
        area: 0.5 * area2.abs(),
        perimeter: perim,
        loops,
        min: lo,
        max: hi,
        segs,
        color_index,
    })
}

fn bbox_of(parts: &[(String, &PolyMesh)]) -> Aabb {
    let mut bb = Aabb::empty();
    for (_, m) in parts {
        for &p in &m.verts {
            bb.include(p);
        }
    }
    bb
}

/// Cut every part with `spec` (mid-plane offsets resolve against all parts together).
pub fn cut_parts(parts: &[(String, &PolyMesh)], spec: &PlaneSpec, unit: Unit) -> SectionCut {
    let plane = spec.resolve(&bbox_of(parts));
    let mut out = Vec::new();
    let mut missed = Vec::new();
    for (i, (name, mesh)) in parts.iter().enumerate() {
        match cut_mesh(name, mesh, &plane, i) {
            Some(ps) => out.push(ps),
            None => {
                let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
                for &p in &mesh.verts {
                    let d = p.dot(plane.normal);
                    lo = lo.min(d);
                    hi = hi.max(d);
                }
                missed.push((name.clone(), lo, hi));
            }
        }
    }
    SectionCut {
        plane,
        unit: unit.symbol().to_string(),
        parts: out,
        missed,
    }
}

const BG: [u8; 3] = [250, 251, 253];
const INK: [u8; 3] = [34, 40, 52];
const GRID: [u8; 3] = [222, 226, 234];
const GRID_AXIS: [u8; 3] = [170, 178, 192];

/// Greedily wrap `tokens` (joined by two spaces) into lines no wider than `max_px`.
fn wrap(tokens: &[String], scale: i32, max_px: i32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for t in tokens {
        let cand = if cur.is_empty() {
            t.clone()
        } else {
            format!("{cur}  {t}")
        };
        if !cur.is_empty() && text_width(&cand, scale) > max_px {
            lines.push(std::mem::take(&mut cur));
            cur = t.clone();
        } else {
            cur = cand;
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

/// Draw the cross-section as a `size`-wide PNG (height grows with the header).
pub fn render_section_png(cut: &SectionCut, size: usize) -> Result<Vec<u8>, String> {
    let (lo, hi) = cut.bounds().ok_or_else(|| {
        let spans: Vec<String> = cut
            .missed
            .iter()
            .map(|(n, a, b)| format!("{n} {a:.3}..{b:.3}"))
            .collect();
        format!(
            "section {} does not cut any part (extent along the plane normal: {})",
            cut.plane.label,
            if spans.is_empty() {
                "no parts".to_string()
            } else {
                spans.join(", ")
            }
        )
    })?;
    let w = size.clamp(256, 2048) as i32;
    let ts = if w >= 640 { 2 } else { 1 };
    let line_h = 9 * ts;
    let margin = 6 * ts + 4;
    let pl = &cut.plane;
    let unit = cut.unit.to_ascii_uppercase();
    let span = [(hi[0] - lo[0]).max(1e-9), (hi[1] - lo[1]).max(1e-9)];
    let step = nice_step(span[0].max(span[1]), 8.0);

    // Header text.
    let loops: usize = cut.parts.iter().map(|p| p.loops).sum();
    let mut tokens = vec![
        format!("SECTION {}", pl.label.to_ascii_uppercase()),
        format!(
            "SEEN FROM {}",
            axis_word(pl.u.cross(pl.v)).to_ascii_uppercase()
        ),
        format!("AREA {:.4} {unit}^2", cut.total_area()),
        format!("LOOPS {loops}"),
        format!(
            "BBOX {}[{:.3},{:.3}] {}[{:.3},{:.3}] {unit}",
            pl.u_name.to_ascii_uppercase(),
            lo[0],
            hi[0],
            pl.v_name.to_ascii_uppercase(),
            lo[1],
            hi[1]
        ),
        format!("SIZE {:.3} X {:.3}", span[0], span[1]),
        format!("GRID {} {unit}", fmt_num(step, step)),
    ];
    if !cut.missed.is_empty() {
        let names: Vec<String> = cut
            .missed
            .iter()
            .take(3)
            .map(|m| m.0.to_ascii_uppercase())
            .collect();
        let more = if cut.missed.len() > 3 {
            format!(" +{}", cut.missed.len() - 3)
        } else {
            String::new()
        };
        tokens.push(format!("NOT CUT: {}{more}", names.join(",")));
    }
    let header = wrap(&tokens, ts, w - 2 * margin);
    let max_legend = 8usize;
    let legend_n = cut.parts.len().min(max_legend) + usize::from(cut.parts.len() > max_legend);
    let top = margin + (header.len() as i32) * line_h + 4 + legend_n as i32 * line_h + 6;

    // Plot area: left gutter for v labels, bottom strip for u labels + scale bar.
    let label_chars = {
        let a = fmt_num((lo[1] / step).floor() * step, step);
        let b = fmt_num((hi[1] / step).ceil() * step, step);
        a.len().max(b.len()) as i32
    };
    let gutter = label_chars * 6 * ts + 8;
    let plot_x0 = margin + gutter;
    let plot_x1 = w - margin;
    let plot_w = plot_x1 - plot_x0;
    let plot_h = ((plot_w as f64) * (span[1] / span[0]))
        .clamp(plot_w as f64 * 0.35, plot_w as f64 * 1.1) as i32;
    let plot_y0 = top;
    let plot_y1 = top + plot_h;
    let h = plot_y1 + 2 * line_h + 3 * line_h / 2 + margin;
    let mut cv = Canvas::new(w as usize, h as usize, BG);

    let pad = 0.06;
    let scale = ((plot_w as f64) * (1.0 - 2.0 * pad) / span[0])
        .min((plot_h as f64) * (1.0 - 2.0 * pad) / span[1]);
    let mid = [0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1])];
    let pcx = 0.5 * (plot_x0 + plot_x1) as f64;
    let pcy = 0.5 * (plot_y0 + plot_y1) as f64;
    let sx = |u: f64| pcx + (u - mid[0]) * scale;
    let sy = |v: f64| pcy - (v - mid[1]) * scale;
    let ux = |x: f64| mid[0] + (x - pcx) / scale;
    let vy = |y: f64| mid[1] - (y - pcy) / scale;

    // Grid + labels.
    cv.fill_rect(plot_x0, plot_y0, plot_x1, plot_y1, [255, 255, 255]);
    let (u_lo, u_hi) = (ux(plot_x0 as f64), ux(plot_x1 as f64));
    let (v_lo, v_hi) = (vy(plot_y1 as f64), vy(plot_y0 as f64));
    let label_every_u = {
        let widest = text_width(&fmt_num(u_hi.abs().max(u_lo.abs()), step), ts) + 6 * ts;
        ((widest as f64) / (step * scale)).ceil().max(1.0) as i64
    };
    let mut k = (u_lo / step).ceil() as i64;
    while (k as f64) * step <= u_hi {
        let u = k as f64 * step;
        let x = sx(u).round() as f32;
        cv.line(
            x,
            plot_y0 as f32,
            x,
            (plot_y1 - 1) as f32,
            if k == 0 { GRID_AXIS } else { GRID },
            1,
        );
        if k.rem_euclid(label_every_u) == 0 {
            let s = fmt_num(u, step);
            let tw = text_width(&s, ts) - ts;
            cv.text(x as i32 - tw / 2, plot_y1 + 4, &s, ts, INK);
        }
        k += 1;
    }
    let label_every_v = ((line_h as f64 + 2.0) / (step * scale)).ceil().max(1.0) as i64;
    let mut k = (v_lo / step).ceil() as i64;
    while (k as f64) * step <= v_hi {
        let v = k as f64 * step;
        let y = sy(v).round() as f32;
        cv.line(
            plot_x0 as f32,
            y,
            (plot_x1 - 1) as f32,
            y,
            if k == 0 { GRID_AXIS } else { GRID },
            1,
        );
        if k.rem_euclid(label_every_v) == 0 {
            let s = fmt_num(v, step);
            let tw = text_width(&s, ts) - ts;
            cv.text(plot_x0 - 6 - tw, y as i32 - 7 * ts / 2, &s, ts, INK);
        }
        k += 1;
    }
    cv.rect_outline(plot_x0, plot_y0, plot_x1, plot_y1, GRID_AXIS);

    // Filled material: non-zero winding scanline per part (holes stay open).
    for p in &cut.parts {
        let fill = mix_rgb(part_color(p.color_index), [255, 255, 255], 0.25);
        for y in plot_y0..plot_y1 {
            let v = vy(y as f64 + 0.5);
            let mut xs: Vec<(f64, i32)> = Vec::new();
            for s in &p.segs {
                let (a, b) = (s[0], s[1]);
                if (a[1] <= v) != (b[1] <= v) {
                    let t = (v - a[1]) / (b[1] - a[1]);
                    let u = a[0] + t * (b[0] - a[0]);
                    xs.push((sx(u), if b[1] > a[1] { 1 } else { -1 }));
                }
            }
            xs.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut wind = 0;
            for i in 0..xs.len() {
                wind += xs[i].1;
                if wind != 0 && i + 1 < xs.len() {
                    let x0 = (xs[i].0 - 0.5).ceil() as i32;
                    let x1 = (xs[i + 1].0 - 0.5).floor() as i32;
                    for x in x0.max(plot_x0)..=x1.min(plot_x1 - 1) {
                        cv.set(x, y, fill);
                    }
                }
            }
        }
    }
    // Outlines on top.
    for p in &cut.parts {
        let edge = scale_rgb(part_color(p.color_index), 0.5);
        for s in &p.segs {
            cv.line(
                sx(s[0][0]) as f32,
                sy(s[0][1]) as f32,
                sx(s[1][0]) as f32,
                sy(s[1][1]) as f32,
                edge,
                2,
            );
        }
    }

    // Header + legend.
    let mut y = margin;
    for l in &header {
        cv.text(margin, y, l, ts, INK);
        y += line_h;
    }
    y += 4;
    for p in cut.parts.iter().take(max_legend) {
        let sw = 7 * ts;
        cv.fill_rect(
            margin,
            y,
            margin + sw,
            y + sw,
            mix_rgb(part_color(p.color_index), [255, 255, 255], 0.25),
        );
        cv.rect_outline(
            margin,
            y,
            margin + sw,
            y + sw,
            scale_rgb(part_color(p.color_index), 0.5),
        );
        let txt = format!(
            "{}  AREA {:.4}  LOOPS {}  {}[{:.3},{:.3}] {}[{:.3},{:.3}]",
            p.name.to_ascii_uppercase(),
            p.area,
            p.loops,
            pl.u_name.to_ascii_uppercase(),
            p.min[0],
            p.max[0],
            pl.v_name.to_ascii_uppercase(),
            p.min[1],
            p.max[1]
        );
        cv.text(margin + sw + 3 * ts, y, &txt, ts, INK);
        y += line_h;
    }
    if cut.parts.len() > max_legend {
        cv.text(
            margin,
            y,
            &format!(
                "+{} MORE PARTS (SEE TEXT REPORT)",
                cut.parts.len() - max_legend
            ),
            ts,
            INK,
        );
    }

    // Axis names and scale bar under the plot.
    let by = plot_y1 + 4 + line_h + line_h / 2;
    let bar_px = (step * scale).round() as i32;
    let bx = plot_x0;
    cv.fill_rect(bx, by + 3 * ts, bx + bar_px, by + 4 * ts + 1, INK);
    cv.fill_rect(bx, by, bx + ts.max(2), by + 7 * ts, INK);
    cv.fill_rect(bx + bar_px - ts.max(2), by, bx + bar_px, by + 7 * ts, INK);
    let bar_txt = format!("{} {unit}", fmt_num(step, step));
    cv.text(bx + bar_px + 4 * ts, by, &bar_txt, ts, INK);
    let axes = format!(
        "RIGHT +{}  UP +{}",
        pl.u_name.to_ascii_uppercase(),
        pl.v_name.to_ascii_uppercase()
    );
    cv.text(plot_x1 - text_width(&axes, ts), by, &axes, ts, INK);
    Ok(cv.png())
}

/// Studio view that looks most squarely at the cap of `normal`: `iso` when it sees the cap at
/// a reasonable angle, otherwise the best axis view.
pub fn auto_cutaway_view(normal: Vec3) -> &'static str {
    let score = |v: &str| {
        crate::view_util::Camera::named(v)
            .map(|(c, _)| normal.dot(c.fwd).abs())
            .unwrap_or(0.0)
    };
    if score("iso") >= 0.35 {
        return "iso";
    }
    let mut best = ("iso", score("iso"));
    for v in ["front", "back", "right", "left", "top"] {
        let s = score(v);
        if s > best.1 + 1e-9 {
            best = (v, s);
        }
    }
    best.0
}

/// Clip every part at the plane (the half facing the camera is removed), colour the caps with
/// the part palette, and render one studio view of the remainder. `view` is a studio view name
/// or `auto` (see [`auto_cutaway_view`]).
pub fn render_cutaway_png(
    parts: &[(String, &PolyMesh)],
    spec: &PlaneSpec,
    size: usize,
    view: &str,
) -> Result<Vec<u8>, String> {
    let plane = spec.resolve(&bbox_of(parts));
    let view = if view.eq_ignore_ascii_case("auto") {
        auto_cutaway_view(plane.normal)
    } else {
        view
    };
    let (cam, _) = crate::view_util::Camera::named(view)?;
    let n = plane.normal;
    // Keep the side whose cap faces the camera: cap normal +n when keeping n.p <= d.
    let keep_below = n.dot(-cam.fwd) >= 0.0;
    const CUT_OP: u32 = u32::MAX - 0x5ec;
    let mut merged = PolyMesh::new();
    let mut any = false;
    for (i, (name, mesh)) in parts.iter().enumerate() {
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for &p in &mesh.verts {
            let d = p.dot(n) - plane.offset;
            lo = lo.min(d);
            hi = hi.max(d);
        }
        let eps = 1e-9 * (1.0 + lo.abs().max(hi.abs()));
        let fully_kept = if keep_below { hi <= eps } else { lo >= -eps };
        let fully_gone = if keep_below { lo >= -eps } else { hi <= eps };
        let mut piece = if fully_kept {
            (*mesh).clone()
        } else if fully_gone {
            continue;
        } else {
            crate::remesh::bisect_mesh(mesh, n, plane.offset, !keep_below, CUT_OP)
                .map_err(|e| format!("cutaway: part '{name}': {e}"))?
        };
        // Neutral body so the part-coloured caps (same colours as the section image) stand out.
        let c = part_color(i);
        piece.materials = vec![
            Material {
                name: "cutaway_body".into(),
                color: [0.80, 0.82, 0.85, 1.0],
                roughness: 0.7,
                ..Material::default()
            },
            Material {
                name: format!("section_cap_{i}"),
                color: [
                    c[0] as f32 / 255.0,
                    c[1] as f32 / 255.0,
                    c[2] as f32 / 255.0,
                    1.0,
                ],
                roughness: 0.9,
                ..Material::default()
            },
        ];
        for f in &mut piece.faces {
            f.mat_id = u16::from(f.op_id == CUT_OP && f.has_tag("bisect_cap"));
        }
        merged.append_mesh(&piece);
        any = true;
    }
    if !any {
        return Err(format!(
            "cutaway {}: nothing remains on the kept side of the plane (the side facing away from the {} camera)",
            plane.label, view
        ));
    }
    crate::render::render_view_png_bytes(&merged, size, view)
}
