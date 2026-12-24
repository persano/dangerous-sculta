//! Faces of two parts that lie in one plane and face the same way, in clearly different colours (#927).

use crate::math::Vec3;
use crate::mesh::PolyMesh;

/// Linear RGB distance under which two colours flicker too faintly to matter.
const COLOUR_GAP: f64 = 0.25;
/// Face pairs beyond which the check is skipped: it is a hint, not worth seconds.
const PAIR_CAP: usize = 4_000_000;

pub(crate) struct Tri {
    p: [Vec3; 3],
    lo: [f64; 3],
    hi: [f64; 3],
    n: Vec3,
    rgb: [f64; 3],
}

/// Triangulate once per part: a board touches many parts.
pub(crate) fn tris(mesh: &PolyMesh) -> Vec<Tri> {
    let m = mesh.triangulated();
    m.faces
        .iter()
        .enumerate()
        .map(|(fi, f)| {
            let c = m.materials.get(f.mat_id as usize).map_or([0.8; 4], |mat| mat.color);
            let p = [m.verts[f.verts[0]], m.verts[f.verts[1]], m.verts[f.verts[2]]];
            let c3 = p.map(Vec3::to_array);
            Tri {
                p,
                lo: [0, 1, 2].map(|k| c3[0][k].min(c3[1][k]).min(c3[2][k])),
                hi: [0, 1, 2].map(|k| c3[0][k].max(c3[1][k]).max(c3[2][k])),
                n: m.face_normal(fi),
                rgb: [0, 1, 2].map(|k| f64::from(c[k]).powf(2.2)),
            }
        })
        .collect()
}

/// Area shared by two triangles of one plane: `b` clipped by the edges of `a`, seen along
/// the normal's largest axis. Also returns a point of the shared region.
fn shared(a: &Tri, b: &Tri) -> Option<(f64, Vec3)> {
    let abs = [a.n.x.abs(), a.n.y.abs(), a.n.z.abs()];
    let drop = if abs[0] >= abs[1] && abs[0] >= abs[2] { 0 } else if abs[1] >= abs[2] { 1 } else { 2 };
    let flat = |v: Vec3| match drop {
        0 => (v.y, v.z),
        1 => (v.z, v.x),
        _ => (v.x, v.y),
    };
    let side = |p: (f64, f64), q: (f64, f64), r: (f64, f64)| {
        (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0)
    };
    let clip = a.p.map(flat);
    let turn = side(clip[0], clip[1], clip[2]).signum();
    let mut poly: Vec<(f64, f64)> = b.p.map(flat).to_vec();
    for i in 0..3 {
        let (p, q) = (clip[i], clip[(i + 1) % 3]);
        let mut next = Vec::with_capacity(poly.len() + 1);
        for j in 0..poly.len() {
            let (s, e) = (poly[j], poly[(j + 1) % poly.len()]);
            let (ds, de) = (turn * side(p, q, s), turn * side(p, q, e));
            if ds >= 0.0 {
                next.push(s);
            }
            if (ds >= 0.0) != (de >= 0.0) {
                let t = ds / (ds - de);
                next.push((s.0 + (e.0 - s.0) * t, s.1 + (e.1 - s.1) * t));
            }
        }
        poly = next;
        if poly.len() < 3 {
            return None;
        }
    }
    let twice: f64 = (0..poly.len())
        .map(|i| {
            let (s, e) = (poly[i], poly[(i + 1) % poly.len()]);
            s.0 * e.1 - e.0 * s.1
        })
        .sum();
    let area = 0.5 * twice.abs() / abs[drop];
    // Back to 3D: the mean of the shared corners, lifted onto the plane of `a`.
    let n = poly.len() as f64;
    let (u, v) = poly.iter().fold((0.0, 0.0), |acc, p| (acc.0 + p.0 / n, acc.1 + p.1 / n));
    let d = a.n.dot(a.p[0]);
    let at = match drop {
        0 => Vec3::new((d - a.n.y * u - a.n.z * v) / a.n.x, u, v),
        1 => Vec3::new(v, (d - a.n.z * u - a.n.x * v) / a.n.y, u),
        _ => Vec3::new(u, v, (d - a.n.x * u - a.n.y * v) / a.n.z),
    };
    Some((area, at))
}

/// Total clashing area, with the facing and a point of its largest piece; `None` when it is
/// too small to see (under a 2% square of the joint size).
pub(crate) fn coplanar_clash(a: &PolyMesh, ta: &[Tri], b: &PolyMesh, tb: &[Tri]) -> Option<(f64, Vec3, Vec3)> {
    let (box_a, other) = (a.aabb(), b.aabb());
    let mut joint = box_a;
    joint.include(other.min);
    joint.include(other.max);
    let size = joint.size().len().max(1e-9);
    let (flat, min_area) = (1e-4 * size, 4e-4 * size * size);
    // Only triangles reaching into both parts' boxes can share area; sweep those along x.
    let lo = [0, 1, 2].map(|k| box_a.min.to_array()[k].max(other.min.to_array()[k]) - flat);
    let hi = [0, 1, 2].map(|k| box_a.max.to_array()[k].min(other.max.to_array()[k]) + flat);
    let meets = |t: &Tri| (0..3).all(|k| t.lo[k] <= hi[k] && t.hi[k] >= lo[k]);
    let ta: Vec<&Tri> = ta.iter().filter(|t| meets(t)).collect();
    let mut tb: Vec<&Tri> = tb.iter().filter(|t| meets(t)).collect();
    tb.sort_by(|x, y| x.lo[0].total_cmp(&y.lo[0]));
    if ta.len().saturating_mul(tb.len()) > PAIR_CAP {
        return None;
    }
    let (mut total, mut largest) = (0.0, None::<(f64, Vec3, Vec3)>);
    for x in &ta {
        let end = tb.partition_point(|y| y.lo[0] <= x.hi[0]);
        for y in &tb[..end] {
            if (0..3).any(|k| y.lo[k] > x.hi[k] + flat || y.hi[k] < x.lo[k] - flat) {
                continue;
            }
            let gap: f64 = (0..3).map(|k| (x.rgb[k] - y.rgb[k]).powi(2)).sum();
            if gap.sqrt() < COLOUR_GAP
                || x.n.dot(y.n) < 0.999
                || y.p.iter().any(|&p| x.n.dot(p - x.p[0]).abs() > flat)
            {
                continue;
            }
            if let Some((area, at)) = shared(x, y) {
                total += area;
                if largest.is_none_or(|(most, _, _)| area > most) {
                    largest = Some((area, x.n, at));
                }
            }
        }
    }
    largest.filter(|_| total >= min_area).map(|(_, n, at)| (total, n, at))
}
