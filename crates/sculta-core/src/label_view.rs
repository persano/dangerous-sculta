//! Labelled views: number the visible faces (and prominent edges) of a render and give, for
//! each tag, the selector string a Sculta-Pipe script can pass to `extrude` / `inset` / `mat` /
//! `color(faces=)` / `bevel` to address that geometry, plus its centre and normal.
//!
//! - Faces are grouped into *regions*: connected faces whose shared edges bend by less than
//!   25 degrees (a planar face split into many polygons, or a whole cylinder wall, is one tag).
//! - Edges are the region boundaries, split into connected chains.
//! - Tags are numbered over **all** regions/chains in part order, so `F3` names the same region
//!   in every view of an unchanged scene and part selection; only visible ones are drawn and listed.
//! - Selectors are searched over the existing simple selectors (`top`, `max_z`, `tag:NAME`,
//!   `z>0.25`, `vertical`, `sharp:<deg>`, ...) joined with `&`. Each selector in the legend was
//!   parsed back and evaluated on the mesh, and the legend states how many faces/edges it matches
//!   versus the tagged set, so an inexact selector is never presented as exact.

use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::selector::{EdgeSelector, FaceSelector};
use crate::view_util::{
    mix_rgb, part_color, scale_rgb, text_width, Camera, Canvas, Projector, NO_ID,
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// Candidate selector terms with the members (faces or edges) each one matches.
type Terms = Vec<(String, Vec<bool>)>;

/// Faces sharing an edge that bends less than this are one region.
const REGION_BEND_DEG: f64 = 25.0;
/// Most conjunction terms tried for one selector.
const MAX_TERMS: usize = 4;

/// Options for [`render_labels`].
#[derive(Debug, Clone)]
pub struct LabelOptions {
    pub view: String,
    pub size: usize,
    pub max_faces: usize,
    pub max_edges: usize,
}

impl Default for LabelOptions {
    fn default() -> Self {
        Self {
            view: "iso".into(),
            size: 768,
            max_faces: 40,
            max_edges: 16,
        }
    }
}

/// One labelled face region.
#[derive(Debug, Clone, Serialize)]
pub struct FaceLabel {
    pub tag: String,
    pub part: String,
    /// Selector string for `extrude` / `inset` / `mat(faces=)` / `color(faces=)`.
    pub selector: String,
    /// Faces the selector matches on the part.
    pub matched: usize,
    /// Faces in the tagged region.
    pub region_faces: usize,
    /// True when the selector matches exactly the region's faces.
    pub exact: bool,
    pub centre: [f64; 3],
    pub normal: [f64; 3],
    pub area: f64,
    pub planar: bool,
    /// For curved regions whose normals cancel out (cylinder walls, bores): the direction the
    /// normals are most perpendicular to (the cylinder axis).
    pub axis: Option<[f64; 3]>,
    pub visible_px: usize,
}

/// One labelled edge chain.
#[derive(Debug, Clone, Serialize)]
pub struct EdgeLabel {
    pub tag: String,
    pub part: String,
    /// Selector string for `bevel`.
    pub selector: String,
    pub matched: usize,
    pub chain_edges: usize,
    pub exact: bool,
    pub mid: [f64; 3],
    pub dir: [f64; 3],
    pub length: f64,
    /// Bend between the two regions it separates, in degrees (180 = open boundary).
    pub bend_deg: f64,
}

/// A rendered label sheet: the PNG plus its legend.
#[derive(Debug, Clone, Serialize)]
pub struct LabelSheet {
    pub view: String,
    pub faces: Vec<FaceLabel>,
    pub edges: Vec<EdgeLabel>,
    pub total_faces: usize,
    pub total_edges: usize,
    #[serde(skip)]
    pub png: Vec<u8>,
}

impl LabelSheet {
    /// Agent-facing legend (one line per tag).
    pub fn legend(&self) -> String {
        let mut out = format!(
            "labels {}: {} of {} face regions, {} of {} edge chains labelled (tags are fixed across views for the same scene and part selection; re-run after any edit)\n\
             use: p = p | extrude(\"<face sel>\", d) | inset(\"<face sel>\", amt) | bevel(\"<edge sel>\", w); mat(..., faces=\"<face sel>\")",
            self.view,
            self.faces.len(),
            self.total_faces,
            self.edges.len(),
            self.total_edges
        );
        for f in &self.faces {
            out.push_str(&format!(
                "\n{} {} face sel=\"{}\" {} c=({}) n=({}) {}{} area={:.4}",
                f.tag,
                f.part,
                f.selector,
                match_note(f.exact, f.matched, f.region_faces, "face"),
                v3(f.centre),
                v3(f.normal),
                if f.planar { "planar" } else { "curved" },
                f.axis
                    .map(|a| format!(" axis=({})", v3(a)))
                    .unwrap_or_default(),
                f.area
            ));
        }
        for e in &self.edges {
            out.push_str(&format!(
                "\n{} {} edge sel=\"{}\" {} mid=({}) dir=({}) len={:.4} bend={:.0}deg",
                e.tag,
                e.part,
                e.selector,
                match_note(e.exact, e.matched, e.chain_edges, "edge"),
                v3(e.mid),
                v3(e.dir),
                e.length,
                e.bend_deg
            ));
        }
        out
    }
}

fn match_note(exact: bool, matched: usize, own: usize, what: &str) -> String {
    let pl = |n: usize| {
        if n == 1 {
            what.to_string()
        } else {
            format!("{what}s")
        }
    };
    if exact {
        format!("exact ({own} {})", pl(own))
    } else {
        format!(
            "inexact: matches {matched} {}, tagged {own} (+{} other {})",
            pl(matched),
            matched.saturating_sub(own),
            pl(matched.saturating_sub(own))
        )
    }
}

fn v3(a: [f64; 3]) -> String {
    let f = |x: f64| {
        let s = format!("{x:.3}");
        if s == "-0.000" {
            "0.000".to_string()
        } else {
            s
        }
    };
    format!("{},{},{}", f(a[0]), f(a[1]), f(a[2]))
}

/// A connected set of faces bending less than [`REGION_BEND_DEG`] across shared edges.
#[derive(Debug, Clone)]
struct Region {
    faces: Vec<usize>,
    centre: Vec3,
    normal: Vec3,
    area: f64,
    planar: bool,
    axis: Option<Vec3>,
}

#[derive(Debug, Clone)]
struct Chain {
    edges: Vec<(usize, usize)>,
    bend_deg: f64,
    length: f64,
}

struct PartTopo {
    regions: Vec<Region>,
    face_region: Vec<usize>,
    chains: Vec<Chain>,
}

fn find(p: &mut [usize], mut x: usize) -> usize {
    while p[x] != x {
        p[x] = p[p[x]];
        x = p[x];
    }
    x
}

fn part_topology(m: &PolyMesh) -> PartTopo {
    let nf = m.faces.len();
    let normals: Vec<Vec3> = (0..nf).map(|f| m.face_normal(f)).collect();
    let adj = m.build_adjacency();
    let mut edges: Vec<((usize, usize), Vec<usize>)> = adj
        .edge_faces
        .iter()
        .map(|(k, v)| (*k, v.to_vec()))
        .collect();
    edges.sort_unstable_by_key(|e| e.0);
    let cos_bend = REGION_BEND_DEG.to_radians().cos();
    let mut parent: Vec<usize> = (0..nf).collect();
    for (_, fs) in &edges {
        if fs.len() == 2 && normals[fs[0]].dot(normals[fs[1]]) >= cos_bend {
            let a = find(&mut parent, fs[0]);
            let b = find(&mut parent, fs[1]);
            if a != b {
                parent[a.max(b)] = a.min(b);
            }
        }
    }
    // Regions numbered by their smallest face index.
    let mut root_region: BTreeMap<usize, usize> = BTreeMap::new();
    let mut face_region = vec![0usize; nf];
    let mut regions: Vec<Region> = Vec::new();
    for (f, slot) in face_region.iter_mut().enumerate() {
        let r = find(&mut parent, f);
        let next = root_region.len();
        let ri = *root_region.entry(r).or_insert(next);
        if ri == regions.len() {
            regions.push(Region {
                faces: Vec::new(),
                centre: Vec3::ZERO,
                normal: Vec3::ZERO,
                area: 0.0,
                planar: true,
                axis: None,
            });
        }
        regions[ri].faces.push(f);
        *slot = ri;
    }
    for r in &mut regions {
        let mut c = Vec3::ZERO;
        let mut n = Vec3::ZERO;
        let mut a = 0.0;
        let mut cov = [[0.0f64; 3]; 3];
        for &f in &r.faces {
            let fa = m.face_area(f);
            c += m.face_centroid(f) * fa;
            n += normals[f] * fa;
            a += fa;
            let nf = normals[f].to_array();
            for (i, row) in cov.iter_mut().enumerate() {
                for (j, v) in row.iter_mut().enumerate() {
                    *v += fa * nf[i] * nf[j];
                }
            }
        }
        if a > 0.0 && n.len() < 0.5 * a {
            r.axis = Some(least_axis(&cov));
        }
        r.centre = if a > 0.0 {
            c / a
        } else {
            m.face_centroid(r.faces[0])
        };
        r.normal = n.normalized();
        r.area = a;
        let cos_planar = 0.5f64.to_radians().cos();
        r.planar = r
            .faces
            .iter()
            .all(|&f| normals[f].dot(r.normal) >= cos_planar);
    }
    // Boundary edges grouped by region pair, then split into connected chains.
    let mut by_pair: BTreeMap<(usize, usize), Vec<(usize, usize)>> = BTreeMap::new();
    let mut pair_bend: BTreeMap<(usize, usize), f64> = BTreeMap::new();
    for (k, fs) in &edges {
        let pair = match fs.len() {
            1 => (face_region[fs[0]], usize::MAX),
            2 if face_region[fs[0]] != face_region[fs[1]] => {
                let (a, b) = (face_region[fs[0]], face_region[fs[1]]);
                (a.min(b), a.max(b))
            }
            _ => continue,
        };
        let bend = if fs.len() == 2 {
            m.dihedral_angle(fs[0], fs[1]).to_degrees()
        } else {
            180.0
        };
        let e = pair_bend.entry(pair).or_insert(bend);
        *e = e.min(bend);
        by_pair.entry(pair).or_default().push(*k);
    }
    let mut chains = Vec::new();
    for (pair, es) in by_pair {
        let mut vid: BTreeMap<usize, usize> = BTreeMap::new();
        for &(u, v) in &es {
            for x in [u, v] {
                let n = vid.len();
                vid.entry(x).or_insert(n);
            }
        }
        let mut p: Vec<usize> = (0..vid.len()).collect();
        for &(u, v) in &es {
            let a = find(&mut p, vid[&u]);
            let b = find(&mut p, vid[&v]);
            if a != b {
                p[a.max(b)] = a.min(b);
            }
        }
        let mut groups: BTreeMap<usize, Vec<(usize, usize)>> = BTreeMap::new();
        for &(u, v) in &es {
            let r = find(&mut p, vid[&u]);
            groups.entry(r).or_default().push((u, v));
        }
        let mut gs: Vec<Vec<(usize, usize)>> = groups.into_values().collect();
        gs.sort_by_key(|g| g[0]);
        for g in gs {
            let length = g
                .iter()
                .map(|&(u, v)| (m.verts[v] - m.verts[u]).len())
                .sum();
            chains.push(Chain {
                edges: g,
                bend_deg: pair_bend[&pair],
                length,
            });
        }
    }
    chains.sort_by_key(|c| c.edges[0]);
    PartTopo {
        regions,
        face_region,
        chains,
    }
}

/// Eigenvector of the smallest eigenvalue of a symmetric 3x3 matrix (power iteration on
/// `trace * I - m`), sign-normalized so the largest component is positive.
fn least_axis(m: &[[f64; 3]; 3]) -> Vec3 {
    let tr = m[0][0] + m[1][1] + m[2][2];
    let b = |v: Vec3| {
        let a = v.to_array();
        let mut o = [0.0; 3];
        for i in 0..3 {
            o[i] = tr * a[i] - (m[i][0] * a[0] + m[i][1] * a[1] + m[i][2] * a[2]);
        }
        Vec3::new(o[0], o[1], o[2])
    };
    let mut v = Vec3::new(0.3, 0.5, 0.8).normalized();
    for _ in 0..64 {
        let nv = b(v);
        if nv.len_sq() < 1e-30 {
            break;
        }
        v = nv.normalized();
    }
    let a = v.to_array();
    let k = (0..3)
        .max_by(|&i, &j| a[i].abs().total_cmp(&a[j].abs()))
        .unwrap_or(2);
    let v = if a[k] < 0.0 { -v } else { v };
    let r = |x: f64| if x.abs() < 1e-9 { 0.0 } else { x };
    Vec3::new(r(v.x), r(v.y), r(v.z))
}

/// Format a threshold that stays strictly between `inside` and `outside` after a parse round trip.
fn threshold(inside: f64, outside: f64) -> Option<String> {
    let t = 0.5 * (inside + outside);
    for dec in 3..=9 {
        let s = format!("{t:.dec$}");
        let s = if s.starts_with("-0.") && s.trim_start_matches("-0.").chars().all(|c| c == '0') {
            s.trim_start_matches('-').to_string()
        } else {
            s
        };
        if let Ok(v) = s.parse::<f64>() {
            let ok = if inside > outside {
                v > outside && v < inside
            } else {
                v < outside && v > inside
            };
            if ok {
                return Some(s);
            }
        }
    }
    None
}

/// Greedy conjunction search: pick terms (each a superset of `target`) that remove the most
/// non-target members, stop when exact or out of terms, then drop redundant terms.
fn search(target: &[bool], cands: &[(String, Vec<bool>)]) -> (Vec<usize>, Vec<bool>) {
    let n = target.len();
    let covers = |set: &[bool]| (0..n).all(|i| !target[i] || set[i]);
    let usable: Vec<usize> = (0..cands.len()).filter(|&c| covers(&cands[c].1)).collect();
    let mut cur = vec![true; n];
    let mut chosen: Vec<usize> = Vec::new();
    let count = |s: &[bool]| s.iter().filter(|&&b| b).count();
    let goal = count(target);
    while count(&cur) > goal && chosen.len() < MAX_TERMS {
        let mut best: Option<(usize, usize)> = None;
        for &c in &usable {
            if chosen.contains(&c) {
                continue;
            }
            let k = (0..n).filter(|&i| cur[i] && cands[c].1[i]).count();
            if best.is_none_or(|(bk, _)| k < bk) {
                best = Some((k, c));
            }
        }
        match best {
            Some((k, c)) if k < count(&cur) => {
                for i in 0..n {
                    cur[i] = cur[i] && cands[c].1[i];
                }
                chosen.push(c);
            }
            _ => break,
        }
    }
    // Drop terms that no longer narrow the result.
    let mut i = 0;
    while chosen.len() > 1 && i < chosen.len() {
        let without: Vec<usize> = chosen
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != i)
            .map(|(_, c)| *c)
            .collect();
        let mut s = vec![true; n];
        for &c in &without {
            for k in 0..n {
                s[k] = s[k] && cands[c].1[k];
            }
        }
        if count(&s) == count(&cur) {
            chosen = without;
        } else {
            i += 1;
        }
    }
    (chosen, cur)
}

fn axis_val(p: Vec3, a: usize) -> f64 {
    [p.x, p.y, p.z][a]
}

const AXES: [char; 3] = ['x', 'y', 'z'];

/// Coordinate-threshold terms that keep every target member and cut away others.
fn coord_terms(points: &[Vec3], target: &[bool]) -> Vec<String> {
    let mut out = Vec::new();
    for (a, an) in AXES.iter().enumerate() {
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for (i, p) in points.iter().enumerate() {
            if target[i] {
                lo = lo.min(axis_val(*p, a));
                hi = hi.max(axis_val(*p, a));
            }
        }
        let span_eps = 1e-9 * (1.0 + lo.abs().max(hi.abs()));
        let below = points
            .iter()
            .enumerate()
            .filter(|(i, p)| !target[*i] && axis_val(**p, a) < lo - span_eps)
            .map(|(_, p)| axis_val(*p, a))
            .fold(f64::NEG_INFINITY, f64::max);
        let above = points
            .iter()
            .enumerate()
            .filter(|(i, p)| !target[*i] && axis_val(**p, a) > hi + span_eps)
            .map(|(_, p)| axis_val(*p, a))
            .fold(f64::INFINITY, f64::min);
        if below.is_finite() {
            if let Some(t) = threshold(lo, below) {
                out.push(format!("{an}>{t}"));
            }
        }
        if above.is_finite() {
            if let Some(t) = threshold(hi, above) {
                out.push(format!("{an}<{t}"));
            }
        }
    }
    out
}

fn face_set(m: &PolyMesh, sel: &str) -> Option<Vec<bool>> {
    let s = FaceSelector::parse_simple(sel).ok()?;
    let mut v = vec![false; m.faces.len()];
    for f in s.select(m) {
        v[f] = true;
    }
    Some(v)
}

fn face_selector(
    m: &PolyMesh,
    region: &Region,
    generic: &[(String, Vec<bool>)],
) -> (String, usize, bool) {
    let nf = m.faces.len();
    let mut target = vec![false; nf];
    for &f in &region.faces {
        target[f] = true;
    }
    if region.faces.len() == nf {
        return ("all".into(), nf, true);
    }
    let centroids: Vec<Vec3> = (0..nf).map(|f| m.face_centroid(f)).collect();
    let mut cands: Terms = generic.to_vec();
    for t in coord_terms(&centroids, &target) {
        if let Some(set) = face_set(m, &t) {
            cands.push((t, set));
        }
    }
    let (chosen, _) = search(&target, &cands);
    let expr = if chosen.is_empty() {
        "all".to_string()
    } else {
        chosen
            .iter()
            .map(|&c| cands[c].0.as_str())
            .collect::<Vec<_>>()
            .join("&")
    };
    // Evaluate the final string exactly as a script would.
    let got = face_set(m, &expr).unwrap_or_else(|| vec![false; nf]);
    let matched = got.iter().filter(|&&b| b).count();
    let exact = got == target;
    (expr, matched, exact)
}

fn generic_face_terms(m: &PolyMesh) -> Terms {
    let mut names: Vec<String> = [
        "top", "bottom", "front", "back", "left", "right", "sides", "max_z", "min_z", "max_x",
        "min_x", "max_y", "min_y",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let mut tags: BTreeSet<&str> = BTreeSet::new();
    for f in &m.faces {
        for t in &f.tags {
            tags.insert(t.as_str());
        }
    }
    for t in tags {
        if !t.is_empty() && !t.contains('&') && t.trim() == t {
            names.push(format!("tag:{t}"));
        }
    }
    names
        .into_iter()
        .filter_map(|n| face_set(m, &n).map(|s| (n, s)))
        .collect()
}

struct EdgeIndex {
    keys: Vec<(usize, usize)>,
    pos: BTreeMap<(usize, usize), usize>,
}

fn edge_set(m: &PolyMesh, idx: &EdgeIndex, sel: &str) -> Option<Vec<bool>> {
    let s = EdgeSelector::parse_simple(sel).ok()?;
    let mut v = vec![false; idx.keys.len()];
    for e in s.select(m) {
        if let Some(&i) = idx.pos.get(&e) {
            v[i] = true;
        }
    }
    Some(v)
}

fn edge_selector(
    m: &PolyMesh,
    idx: &EdgeIndex,
    chain: &Chain,
    generic: &[(String, Vec<bool>)],
) -> (String, usize, bool) {
    let ne = idx.keys.len();
    let mut target = vec![false; ne];
    for e in &chain.edges {
        if let Some(&i) = idx.pos.get(e) {
            target[i] = true;
        }
    }
    let mids: Vec<Vec3> = idx
        .keys
        .iter()
        .map(|&(u, v)| (m.verts[u] + m.verts[v]) * 0.5)
        .collect();
    let mut cands: Terms = generic.to_vec();
    if chain.bend_deg < 179.0 {
        let deg = (chain.bend_deg - 1.0).floor().max(1.0);
        let t = format!("sharp:{deg}");
        if let Some(s) = edge_set(m, idx, &t) {
            cands.push((t, s));
        }
    }
    for t in coord_terms(&mids, &target) {
        if let Some(s) = edge_set(m, idx, &t) {
            cands.push((t, s));
        }
    }
    let (chosen, _) = search(&target, &cands);
    let expr = if chosen.is_empty() {
        "all".to_string()
    } else {
        chosen
            .iter()
            .map(|&c| cands[c].0.as_str())
            .collect::<Vec<_>>()
            .join("&")
    };
    let got = edge_set(m, idx, &expr).unwrap_or_else(|| vec![false; ne]);
    let matched = got.iter().filter(|&&b| b).count();
    (expr, matched, got == target)
}

fn generic_edge_terms(m: &PolyMesh, idx: &EdgeIndex) -> Terms {
    [
        "sharp",
        "vertical",
        "horizontal",
        "top_rim",
        "bottom_rim",
        "outer_rim",
        "boundary",
    ]
    .iter()
    .filter_map(|n| edge_set(m, idx, n).map(|s| (n.to_string(), s)))
    .collect()
}

/// A part to draw: `labelled == false` parts (e.g. instances) only occlude.
pub struct LabelPart<'a> {
    pub name: String,
    pub mesh: &'a PolyMesh,
    pub labelled: bool,
}

const BG: [u8; 3] = [246, 248, 252];
const INK: [u8; 3] = [30, 36, 48];
const EDGE_HI: [u8; 3] = [236, 120, 20];

#[derive(Clone, Copy)]
struct Rect(i32, i32, i32, i32);

impl Rect {
    fn overlaps(&self, o: &Rect) -> bool {
        self.0 < o.2 && o.0 < self.2 && self.1 < o.3 && o.1 < self.3
    }
}

/// Render the labelled view and build its legend.
pub fn render_labels(parts: &[LabelPart<'_>], opts: &LabelOptions) -> Result<LabelSheet, String> {
    if parts.iter().all(|p| p.mesh.faces.is_empty()) {
        return Err("cannot label an empty scene".into());
    }
    let (cam, view_name) = Camera::named(&opts.view)?;
    let size = opts.size.clamp(256, 2048) as i32;
    let ts = if size >= 640 { 2 } else { 1 };
    let header_h = 9 * ts + 8;
    let mut cv = Canvas::new(size as usize, size as usize, BG);
    let all_pts = parts.iter().flat_map(|p| p.mesh.verts.iter());
    let proj = Projector::fit(cam, all_pts, (0, header_h, size, size), 0.84);

    // Topology + global numbering.
    let topos: Vec<Option<PartTopo>> = parts
        .iter()
        .map(|p| {
            if p.labelled {
                Some(part_topology(p.mesh))
            } else {
                None
            }
        })
        .collect();
    let mut region_base = Vec::with_capacity(parts.len());
    let mut chain_base = Vec::with_capacity(parts.len());
    let (mut nr, mut nc) = (0usize, 0usize);
    for t in &topos {
        region_base.push(nr);
        chain_base.push(nc);
        if let Some(t) = t {
            nr += t.regions.len();
            nc += t.chains.len();
        }
    }
    let occluder_id = NO_ID - 1;

    // Rasterize: flat Lambert shading, id = global region number.
    let light = (-cam.fwd * 0.75 + cam.up * 0.45 + cam.right * 0.3).normalized();
    for (pi, p) in parts.iter().enumerate() {
        let m = p.mesh;
        let pv: Vec<[f32; 3]> = m.verts.iter().map(|&v| proj.project(v)).collect();
        let base = if p.labelled {
            mix_rgb(part_color(pi), [255, 255, 255], 0.55)
        } else {
            [200, 204, 212]
        };
        for fi in 0..m.faces.len() {
            let n = m.face_normal(fi);
            if n.dot(cam.fwd) > 0.0
                && !m
                    .materials
                    .get(m.faces[fi].mat_id as usize)
                    .is_some_and(|mt| mt.double_sided)
            {
                continue;
            }
            let lum = 0.5 + 0.5 * n.dot(light).abs() as f32;
            let c = scale_rgb(base, lum);
            let id = match &topos[pi] {
                Some(t) => (region_base[pi] + t.face_region[fi]) as u32,
                None => occluder_id,
            };
            for tri in m.triangulate_face(fi) {
                cv.tri(pv[tri[0]], pv[tri[1]], pv[tri[2]], c, id);
            }
        }
    }
    let (w, h) = (cv.w as i32, cv.h as i32);
    // Region outlines from id changes.
    let ids = cv.id.clone();
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) as usize;
            let id = ids[i];
            let r = if x + 1 < w { ids[i + 1] } else { id };
            let d = if y + 1 < h { ids[i + w as usize] } else { id };
            if id != r || id != d {
                let dark = if id == NO_ID || r == NO_ID || d == NO_ID {
                    INK
                } else {
                    scale_rgb(cv.get(x, y), 0.45)
                };
                cv.set(x, y, dark);
            }
        }
    }

    // Chamfer distance to the nearest pixel of another id, for interior label anchors.
    let mut dist = vec![i32::MAX / 4; (w * h) as usize];
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) as usize;
            let id = ids[i];
            let edge = x == 0
                || y == 0
                || x == w - 1
                || y == h - 1
                || ids[i - 1] != id
                || ids[i + 1] != id
                || ids[i - w as usize] != id
                || ids[i + w as usize] != id;
            if edge {
                dist[i] = 0;
            }
        }
    }
    for y in 1..h {
        for x in 1..w - 1 {
            let i = (y * w + x) as usize;
            let a = dist[i - 1] + 3;
            let b = dist[i - w as usize] + 3;
            let c = dist[i - w as usize - 1] + 4;
            let d = dist[i - w as usize + 1] + 4;
            dist[i] = dist[i].min(a).min(b).min(c).min(d);
        }
    }
    for y in (0..h - 1).rev() {
        for x in (1..w - 1).rev() {
            let i = (y * w + x) as usize;
            let a = dist[i + 1] + 3;
            let b = dist[i + w as usize] + 3;
            let c = dist[i + w as usize + 1] + 4;
            let d = dist[i + w as usize - 1] + 4;
            dist[i] = dist[i].min(a).min(b).min(c).min(d);
        }
    }
    let mut px_count = vec![0usize; nr];
    let mut anchor = vec![(0i32, 0i32, -1i32); nr];
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) as usize;
            let id = ids[i];
            if (id as usize) < nr {
                px_count[id as usize] += 1;
                if dist[i] > anchor[id as usize].2 {
                    anchor[id as usize] = (x, y, dist[i]);
                }
            }
        }
    }
    let min_px = ((size * size) as usize / 6000).max(12);
    let mut vis: Vec<usize> = (0..nr).filter(|&r| px_count[r] >= min_px).collect();
    vis.sort_by(|&a, &b| px_count[b].cmp(&px_count[a]).then(a.cmp(&b)));
    vis.truncate(opts.max_faces);

    // Map global region -> (part, local region).
    let locate_region = |g: usize| -> (usize, usize) {
        let pi = (0..parts.len())
            .rev()
            .find(|&pi| topos[pi].is_some() && region_base[pi] <= g)
            .unwrap_or(0);
        (pi, g - region_base[pi])
    };

    // Edge visibility by depth-tested samples.
    struct EdgeVis {
        global: usize,
        pi: usize,
        ci: usize,
        samples: Vec<(f32, f32)>,
    }
    let mut edge_vis: Vec<EdgeVis> = Vec::new();
    for (pi, p) in parts.iter().enumerate() {
        let Some(t) = &topos[pi] else { continue };
        let m = p.mesh;
        for (ci, ch) in t.chains.iter().enumerate() {
            let mut samples = Vec::new();
            for &(u, v) in &ch.edges {
                let a = proj.project(m.verts[u]);
                let b = proj.project(m.verts[v]);
                let len = (b[0] - a[0]).hypot(b[1] - a[1]);
                let steps = (len / 3.0).ceil().max(1.0) as i32;
                for s in 0..=steps {
                    let tt = s as f32 / steps as f32;
                    let x = a[0] + (b[0] - a[0]) * tt;
                    let y = a[1] + (b[1] - a[1]) * tt;
                    let z = a[2] + (b[2] - a[2]) * tt;
                    let (xi, yi) = (x.floor() as i32, y.floor() as i32);
                    let mut seen = false;
                    'n: for oy in -1..=1 {
                        for ox in -1..=1 {
                            let (qx, qy) = (xi + ox, yi + oy);
                            if qx < 0 || qy < 0 || qx >= w || qy >= h {
                                continue;
                            }
                            if cv.depth[(qy * w + qx) as usize] >= z - 0.004 {
                                seen = true;
                                break 'n;
                            }
                        }
                    }
                    if seen && xi >= 0 && yi >= 0 && xi < w && yi < h {
                        samples.push((x, y));
                    }
                }
            }
            if samples.len() as f32 * 3.0 >= 18.0 {
                edge_vis.push(EdgeVis {
                    global: chain_base[pi] + ci,
                    pi,
                    ci,
                    samples,
                });
            }
        }
    }
    edge_vis.sort_by(|a, b| {
        b.samples
            .len()
            .cmp(&a.samples.len())
            .then(a.global.cmp(&b.global))
    });
    edge_vis.truncate(opts.max_edges);
    for ev in &edge_vis {
        for win in ev.samples.windows(2) {
            let ((x0, y0), (x1, y1)) = (win[0], win[1]);
            if (x1 - x0).abs() + (y1 - y0).abs() < 6.0 {
                cv.line(x0, y0, x1, y1, EDGE_HI, 2);
            }
        }
    }

    // Selectors (only for what is labelled).
    let mut generic_faces: BTreeMap<usize, Terms> = BTreeMap::new();
    let mut faces_out = Vec::new();
    for &g in &vis {
        let (pi, lr) = locate_region(g);
        let m = parts[pi].mesh;
        let Some(t) = topos[pi].as_ref() else {
            continue;
        };
        let generic = generic_faces
            .entry(pi)
            .or_insert_with(|| generic_face_terms(m));
        let r = &t.regions[lr];
        let (sel, matched, exact) = face_selector(m, r, generic);
        faces_out.push(FaceLabel {
            tag: format!("F{}", g + 1),
            part: parts[pi].name.clone(),
            selector: sel,
            matched,
            region_faces: r.faces.len(),
            exact,
            centre: r.centre.to_array(),
            normal: r.normal.to_array(),
            area: r.area,
            planar: r.planar,
            axis: r.axis.map(|a| a.to_array()),
            visible_px: px_count[g],
        });
    }
    let mut edge_idx: BTreeMap<usize, (EdgeIndex, Terms)> = BTreeMap::new();
    let mut edges_out = Vec::new();
    for ev in &edge_vis {
        let m = parts[ev.pi].mesh;
        let Some(t) = topos[ev.pi].as_ref() else {
            continue;
        };
        let (idx, generic) = edge_idx.entry(ev.pi).or_insert_with(|| {
            let keys = EdgeSelector::All.select(m);
            let pos = keys.iter().enumerate().map(|(i, k)| (*k, i)).collect();
            let idx = EdgeIndex { keys, pos };
            let generic = generic_edge_terms(m, &idx);
            (idx, generic)
        });
        let ch = &t.chains[ev.ci];
        let (sel, matched, exact) = edge_selector(m, idx, ch, generic);
        let mut mid = Vec3::ZERO;
        let mut dir = Vec3::ZERO;
        let mut tot = 0.0;
        for &(u, v) in &ch.edges {
            let d = m.verts[v] - m.verts[u];
            let l = d.len();
            mid += (m.verts[u] + m.verts[v]) * (0.5 * l);
            let d = if dir.dot(d) < 0.0 { -d } else { d };
            dir += d;
            tot += l;
        }
        edges_out.push(EdgeLabel {
            tag: format!("E{}", ev.global + 1),
            part: parts[ev.pi].name.clone(),
            selector: sel,
            matched,
            chain_edges: ch.edges.len(),
            exact,
            mid: if tot > 0.0 {
                (mid / tot).to_array()
            } else {
                m.verts[ch.edges[0].0].to_array()
            },
            dir: dir.normalized().to_array(),
            length: ch.length,
            bend_deg: ch.bend_deg,
        });
    }

    // Tags: faces at their interior anchor, edges next to the middle visible sample.
    let mut placed: Vec<Rect> = Vec::new();
    let mut place = |cv: &mut Canvas, x: i32, y: i32, text: &str, fill: [u8; 3], leader: bool| {
        let tw = text_width(text, ts) - ts + 2 * ts + 2;
        let th = 7 * ts + 2 * ts + 2;
        let offs: [(i32, i32); 9] = if leader {
            [
                (6, -th - 4),
                (6, 4),
                (-tw - 6, -th - 4),
                (-tw - 6, 4),
                (6, -2 * th - 6),
                (-tw - 6, 2 * th),
                (6, 2 * th),
                (-tw / 2, -2 * th - 6),
                (-tw / 2, th + 6),
            ]
        } else {
            [
                (-tw / 2, -th / 2),
                (-tw / 2, -th / 2 - th - 2),
                (-tw / 2, -th / 2 + th + 2),
                (-tw / 2 - tw - 2, -th / 2),
                (tw / 2 + 2, -th / 2),
                (-tw / 2, -th / 2 - 2 * th - 4),
                (-tw / 2, -th / 2 + 2 * th + 4),
                (-tw - 2, -th - 2),
                (2, 2),
            ]
        };
        let mut pick = None;
        for (ox, oy) in offs {
            let r = Rect(x + ox, y + oy, x + ox + tw, y + oy + th);
            let inside = r.0 >= 0 && r.1 >= header_h && r.2 <= w && r.3 <= h;
            if inside && !placed.iter().any(|p| p.overlaps(&r)) {
                pick = Some(r);
                break;
            }
        }
        let r = pick.unwrap_or_else(|| {
            let (ox, oy) = offs[0];
            let x0 = (x + ox).clamp(0, (w - tw).max(0));
            let y0 = (y + oy).clamp(header_h, (h - th).max(header_h));
            Rect(x0, y0, x0 + tw, y0 + th)
        });
        if leader {
            let cx = if r.0 > x { r.0 } else { r.2 - 1 };
            let cy = if r.1 > y { r.1 } else { r.3 - 1 };
            cv.line(x as f32, y as f32, cx as f32, cy as f32, INK, 1);
            cv.fill_rect(x - 2, y - 2, x + 3, y + 3, INK);
        }
        cv.fill_rect(r.0, r.1, r.2, r.3, fill);
        cv.rect_outline(r.0, r.1, r.2, r.3, INK);
        cv.text(r.0 + ts + 1, r.1 + ts + 1, text, ts, INK);
        placed.push(r);
    };
    for &g in &vis {
        let (x, y, d) = anchor[g];
        // Chamfer units are 3 per pixel: regions too thin to hold the tag get a leader line.
        let small = d / 3 < 7 * ts;
        place(
            &mut cv,
            x,
            y,
            &format!("F{}", g + 1),
            [255, 255, 255],
            small,
        );
    }
    for ev in &edge_vis {
        let (x, y) = ev.samples[ev.samples.len() / 2];
        place(
            &mut cv,
            x as i32,
            y as i32,
            &format!("E{}", ev.global + 1),
            [255, 226, 186],
            true,
        );
    }
    let title = format!("LABELS {view_name}  F=FACE  E=EDGE  SELECTORS IN LEGEND");
    cv.text(6, 5, &title, ts, INK);

    let tag_num = |t: &str| t[1..].parse::<usize>().unwrap_or(usize::MAX);
    faces_out.sort_by_key(|f| tag_num(&f.tag));
    edges_out.sort_by_key(|e| tag_num(&e.tag));
    Ok(LabelSheet {
        view: opts.view.to_ascii_lowercase(),
        faces: faces_out,
        edges: edges_out,
        total_faces: nr,
        total_edges: nc,
        png: cv.png(),
    })
}
