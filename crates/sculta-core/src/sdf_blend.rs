//! Pure-Rust Localized Signed Distance Field (SDF) Smooth Boolean Blending
//! ("Fillet Any Boolean": `smooth_add`, `smooth_cut`, `smooth_intersect`).
//!
//! Combines Sculta's fast exact X-scanline Jordan-curve sign rasterizer with `Bvh4`
//! exact triangle distances, C¹ polynomial smooth-min/max blending (`k = radius`),
//! `Q_3` manifold topology guarantee (`WT=ok NM=0 B=0`), and Newton-Raphson zero-level
//! surface projection for smooth organic/cast fillets without external dependencies.

use crate::bvh4::Bvh4;
use crate::invariants::MeshInvariants;
use crate::math::{Aabb, Vec3};
use crate::mesh::PolyMesh;
use crate::spatial::closest_pt_on_tri;
use smallvec::smallvec;

/// Smooth SDF boolean operation kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmoothBoolOp {
    /// Smooth filleted union (`smin(da, db, radius)`).
    Union,
    /// Smooth filleted difference (`smax(da, -db, radius)`).
    Difference,
    /// Smooth filleted intersection (`smax(da, db, radius)`).
    Intersection,
}

#[inline]
fn aabb_contains(bb: &Aabb, p: Vec3) -> bool {
    p.x >= bb.min.x
        && p.x <= bb.max.x
        && p.y >= bb.min.y
        && p.y <= bb.max.y
        && p.z >= bb.min.z
        && p.z <= bb.max.z
}

struct SdfMesh {
    tris: Vec<[Vec3; 3]>,
    tri_aabbs: Vec<Aabb>,
    bvh: Bvh4,
    bounds: Aabb,
}

/// Distances to one mesh along a grid row, in order of increasing x. A step changes a distance by
/// at most its own length, so each result limits the search for the next.
struct RowDistance<'a> {
    mesh: &'a SdfMesh,
    x: f64,
    dist: f64,
}

impl<'a> RowDistance<'a> {
    fn new(mesh: &'a SdfMesh) -> Self {
        Self { mesh, x: 0.0, dist: f64::INFINITY }
    }

    /// Unsigned distance at `p`. `h` is the grid spacing and sets the allowance for rounding.
    fn at(&mut self, p: Vec3, h: f64) -> f64 {
        let reach = self.dist + (p.x - self.x);
        self.x = p.x;
        self.dist = self
            .mesh
            .unsigned_dist_within(p, reach * (1.0 + 1e-9) + 1e-9 * h);
        self.dist
    }
}

impl SdfMesh {
    fn build(mesh: &PolyMesh) -> Result<Self, String> {
        let mut tris = Vec::with_capacity(mesh.faces.len() * 2);
        let mut tri_aabbs = Vec::with_capacity(mesh.faces.len() * 2);
        let mut bounds = Aabb::empty();
        for fi in 0..mesh.faces.len() {
            for [ia, ib, ic] in mesh.triangulate_face(fi) {
                let a = mesh.verts[ia];
                let b = mesh.verts[ib];
                let c = mesh.verts[ic];
                let ab = Aabb {
                    min: a.min(b).min(c),
                    max: a.max(b).max(c),
                };
                bounds.min = bounds.min.min(ab.min);
                bounds.max = bounds.max.max(ab.max);
                tris.push([a, b, c]);
                tri_aabbs.push(ab);
            }
        }
        if tris.is_empty() {
            return Err("smooth boolean: empty mesh".into());
        }
        let bvh = Bvh4::build(tri_aabbs.len(), |i| tri_aabbs[i], |i| tri_aabbs[i].center());
        Ok(Self {
            tris,
            tri_aabbs,
            bvh,
            bounds,
        })
    }

    #[inline]
    fn unsigned_dist(&self, p: Vec3) -> f64 {
        self.unsigned_dist_within(p, f64::INFINITY)
    }

    /// Same result as [`Self::unsigned_dist`], found sooner when the distance is below `bound`.
    fn unsigned_dist_within(&self, p: Vec3, bound: f64) -> f64 {
        let pbb = Aabb { min: p, max: p };
        let bound_d2 = bound * bound;
        let mut best_d2 = bound_d2;
        self.bvh
            .traverse_closest(&pbb, &mut best_d2, false, |leaf, cur| {
                for &ti in leaf {
                    let ab = &self.tri_aabbs[ti as usize];
                    let dx = (ab.min.x - p.x).max(p.x - ab.max.x).max(0.0);
                    let dy = (ab.min.y - p.y).max(p.y - ab.max.y).max(0.0);
                    let dz = (ab.min.z - p.z).max(p.z - ab.max.z).max(0.0);
                    if dx * dx + dy * dy + dz * dz >= *cur {
                        continue;
                    }
                    let t = &self.tris[ti as usize];
                    let q = closest_pt_on_tri(p, t[0], t[1], t[2]);
                    let d2 = (q - p).len_sq();
                    if d2 < *cur {
                        *cur = d2;
                    }
                }
                false
            });
        if best_d2 >= bound_d2 && bound_d2.is_finite() {
            return self.unsigned_dist(p);
        }
        best_d2.sqrt()
    }

    /// Returns `Some(d)` with exact `d == unsigned_dist(p)` whenever `d <= max_d`, or `None` when
    /// `unsigned_dist(p) > max_d`, avoiding BVH traversal beyond `max_d`.
    fn unsigned_dist_capped(&self, p: Vec3, max_d: f64) -> Option<f64> {
        let pbb = Aabb { min: p, max: p };
        let mut best_d2 = max_d * max_d;
        let mut found = false;
        self.bvh
            .traverse_closest(&pbb, &mut best_d2, true, |leaf, cur| {
                for &ti in leaf {
                    let ab = &self.tri_aabbs[ti as usize];
                    let dx = (ab.min.x - p.x).max(p.x - ab.max.x).max(0.0);
                    let dy = (ab.min.y - p.y).max(p.y - ab.max.y).max(0.0);
                    let dz = (ab.min.z - p.z).max(p.z - ab.max.z).max(0.0);
                    if dx * dx + dy * dy + dz * dz > *cur {
                        continue;
                    }
                    let t = &self.tris[ti as usize];
                    let q = closest_pt_on_tri(p, t[0], t[1], t[2]);
                    let d2 = (q - p).len_sq();
                    if d2 < *cur || (!found && d2 <= *cur) {
                        *cur = d2;
                        found = true;
                    }
                }
                false
            });
        found.then(|| best_d2.sqrt())
    }

    /// Returns `true` iff `p` lies at exact zero distance from at least one triangle of `self`.
    fn has_point_on_surface(&self, p: Vec3) -> bool {
        if !aabb_contains(&self.bounds, p) {
            return false;
        }
        let pbb = Aabb { min: p, max: p };
        let mut zero_d2 = 0.0;
        self.bvh.traverse_closest(&pbb, &mut zero_d2, true, |leaf, _| {
            for &ti in leaf {
                let ab = &self.tri_aabbs[ti as usize];
                if !aabb_contains(ab, p) {
                    continue;
                }
                let t = &self.tris[ti as usize];
                let q = closest_pt_on_tri(p, t[0], t[1], t[2]);
                if (q - p).len_sq() == 0.0 {
                    return true;
                }
            }
            false
        })
    }

    /// Exact point-in-solid parity using +X raycast against BVH with caller-provided scratch buffer.
    fn is_inside_point_with_scratch(&self, p: Vec3, cands: &mut Vec<u32>) -> bool {
        if !aabb_contains(&self.bounds, p) {
            return false;
        }
        let py = p.y + 1.137e-9;
        let pz = p.z + 2.713e-9;
        let ray_bb = Aabb {
            min: Vec3::new(p.x, py, pz),
            max: Vec3::new(self.bounds.max.x + 1e-6, py, pz),
        };
        cands.clear();
        self.bvh.query_aabb(&ray_bb, 0.0, cands);
        let mut winding = 0i32;
        for &ti in cands.iter() {
            let [v0, v1, v2] = self.tris[ti as usize];
            let d1y = v1.y - v0.y;
            let d1z = v1.z - v0.z;
            let d2y = v2.y - v0.y;
            let d2z = v2.z - v0.z;
            let det = d1y * d2z - d1z * d2y;
            if det.abs() < 1e-18 {
                continue;
            }
            let ry = py - v0.y;
            let rz = pz - v0.z;
            let inv = 1.0 / det;
            let u = (ry * d2z - rz * d2y) * inv;
            let v = (d1y * rz - d1z * ry) * inv;
            if u >= 0.0 && v >= 0.0 && u + v <= 1.0 {
                let x_hit = v0.x + u * (v1.x - v0.x) + v * (v2.x - v0.x);
                if x_hit > p.x {
                    winding += if det < 0.0 { 1 } else { -1 };
                }
            }
        }
        winding != 0
    }
}

/// Exact separable 3-pass X -> Y -> Z 3x3x3 neighbor-flip detector (`or3_xyz && !and3_xyz`).
///
/// Packs 2-bit `(or, and)` state per cell (`bit 0 = any true`, `bit 1 = all true`) so
/// `flip = (s & 1) != 0 && (s & 2) == 0` is bit-identical to checking all 27 clamped neighbors.
fn compute_neighbor_flip_3d(grid: &[bool], nx: usize, ny: usize, nz: usize) -> Vec<u8> {
    let total = nx * ny * nz;
    let mut buf_x = vec![0u8; total];
    let mut buf_y = vec![0u8; total];
    let mut out = vec![0u8; total];
    if nx == 0 || ny == 0 || nz == 0 {
        return out;
    }

    // Pass 1: X 3-tap (peeled borders 0 and nx-1; branch-free interior 1..nx-1)
    for z in 0..nz {
        for y in 0..ny {
            let row = (z * ny + y) * nx;
            let g = &grid[row..row + nx];
            let dst = &mut buf_x[row..row + nx];
            if nx == 1 {
                dst[0] = if g[0] { 3 } else { 0 };
            } else {
                let b0 = g[0];
                let b1 = g[1];
                dst[0] = u8::from(b0 || b1) | (u8::from(b0 && b1) << 1);
                for x in 1..(nx - 1) {
                    let a = g[x - 1];
                    let b = g[x];
                    let c = g[x + 1];
                    dst[x] = u8::from(a || b || c) | (u8::from(a && b && c) << 1);
                }
                let bn2 = g[nx - 2];
                let bn1 = g[nx - 1];
                dst[nx - 1] = u8::from(bn2 || bn1) | (u8::from(bn2 && bn1) << 1);
            }
        }
    }

    // Pass 2: Y 3-tap
    for z in 0..nz {
        let plane = z * ny * nx;
        for y in 0..ny {
            let r0 = &buf_x[plane + y.saturating_sub(1) * nx..plane + y.saturating_sub(1) * nx + nx];
            let r1 = &buf_x[plane + y * nx..plane + y * nx + nx];
            let r2 = &buf_x[plane + (y + 1).min(ny - 1) * nx..plane + (y + 1).min(ny - 1) * nx + nx];
            let dst = &mut buf_y[plane + y * nx..plane + y * nx + nx];
            for x in 0..nx {
                let (a, b, c) = (r0[x], r1[x], r2[x]);
                dst[x] = ((a | b | c) & 1) | ((a & b & c) & 2);
            }
        }
    }

    // Pass 3: Z 3-tap -> emit 1 iff or_xyz == 1 && and_xyz == 0
    let plane_stride = ny * nx;
    for z in 0..nz {
        let p0 = &buf_y[z.saturating_sub(1) * plane_stride..(z.saturating_sub(1) + 1) * plane_stride];
        let p1 = &buf_y[z * plane_stride..(z + 1) * plane_stride];
        let p2 = &buf_y[(z + 1).min(nz - 1) * plane_stride..((z + 1).min(nz - 1) + 1) * plane_stride];
        let dst = &mut out[z * plane_stride..(z + 1) * plane_stride];
        for i in 0..plane_stride {
            let (a, b, c) = (p0[i], p1[i], p2[i]);
            let o = (a | b | c) & 1;
            let d = (a & b & c) & 2;
            dst[i] = u8::from(o != 0 && d == 0);
        }
    }
    out
}

/// Fast X-scanline Jordan-curve inside/outside grid for a triangle list (same O(T*proj + N^3)
/// method as `remesh_voxel`, avoiding per-grid-point raycasts!).
fn rasterize_inside_grid(
    tris: &[[Vec3; 3]],
    origin: Vec3,
    nx: usize,
    ny: usize,
    nz: usize,
    h: f64,
) -> Vec<bool> {
    let inv_h = 1.0 / h;
    let eps_y = 1.137e-7 * h;
    let eps_z = 2.713e-7 * h;
    let mut scanlines: Vec<smallvec::SmallVec<[(f64, i32); 4]>> =
        vec![smallvec::SmallVec::new(); ny * nz];

    for &[v0, v1, v2] in tris {
        let min_y = v0.y.min(v1.y).min(v2.y);
        let max_y = v0.y.max(v1.y).max(v2.y);
        let min_z = v0.z.min(v1.z).min(v2.z);
        let max_z = v0.z.max(v1.z).max(v2.z);
        let y_lo =
            (((min_y - origin.y) * inv_h).floor() as isize).clamp(0, ny as isize - 1) as usize;
        let y_hi =
            (((max_y - origin.y) * inv_h).ceil() as isize).clamp(0, ny as isize - 1) as usize;
        let z_lo =
            (((min_z - origin.z) * inv_h).floor() as isize).clamp(0, nz as isize - 1) as usize;
        let z_hi =
            (((max_z - origin.z) * inv_h).ceil() as isize).clamp(0, nz as isize - 1) as usize;

        let d1y = v1.y - v0.y;
        let d1z = v1.z - v0.z;
        let d2y = v2.y - v0.y;
        let d2z = v2.z - v0.z;
        let det = d1y * d2z - d1z * d2y;
        if det.abs() < 1e-18 {
            continue;
        }
        let inv_det = 1.0 / det;
        let d1x = v1.x - v0.x;
        let d2x = v2.x - v0.x;
        let delta = if det < 0.0 { 1 } else { -1 };

        let a_u = d2z * inv_det;
        let b_u = -d2y * inv_det;
        let a_v = -d1z * inv_det;
        let b_v = d1y * inv_det;
        let du_dy = a_u * h;
        let dv_dy = a_v * h;
        let ry0 = (origin.y + eps_y - v0.y) + (y_lo as f64) * h;
        let rz_base = origin.z + eps_z - v0.z;
        let u_base = ry0 * a_u;
        let v_base = ry0 * a_v;

        for iz in z_lo..=z_hi {
            let rz = rz_base + (iz as f64) * h;
            let mut u = u_base + rz * b_u;
            let mut v = v_base + rz * b_v;
            let row = iz * ny;
            for iy in y_lo..=y_hi {
                if u >= 0.0 && v >= 0.0 && u + v <= 1.0 {
                    let x_hit = v0.x + u * d1x + v * d2x;
                    scanlines[row + iy].push((x_hit, delta));
                }
                u += du_dy;
                v += dv_dy;
            }
        }
    }

    let mut inside = vec![false; nx * ny * nz];
    for iz in 1..(nz - 1) {
        let row_off = iz * ny;
        for iy in 1..(ny - 1) {
            let xs = &mut scanlines[row_off + iy];
            if xs.len() < 2 {
                continue;
            }
            xs.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
            let base = (iz * ny + iy) * nx;
            let mut winding = 0i32;
            for k in 0..(xs.len() - 1) {
                winding += xs[k].1;
                if winding != 0 {
                    let ix0 = (((xs[k].0 - origin.x) * inv_h).ceil() as isize)
                        .clamp(1, nx as isize - 2) as usize;
                    let ix1 = (((xs[k + 1].0 - origin.x) * inv_h).floor() as isize)
                        .clamp(1, nx as isize - 2) as usize;
                    if ix0 <= ix1 {
                        for ix in ix0..=ix1 {
                            inside[base + ix] = true;
                        }
                    }
                }
            }
        }
    }
    inside
}

/// C¹ quadratic polynomial smooth-min with exact finite support `|a - b| < k`.
#[inline]
fn smin_poly(a: f64, b: f64, k: f64) -> f64 {
    if k <= 1e-12 {
        return a.min(b);
    }
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

#[inline]
fn combine_sdf(da: f64, db: f64, op: SmoothBoolOp, k: f64) -> f64 {
    match op {
        SmoothBoolOp::Union => smin_poly(da, db, k),
        SmoothBoolOp::Difference => -smin_poly(-da, db, k),
        SmoothBoolOp::Intersection => -smin_poly(-da, -db, k),
    }
}

/// Determines which operand meshes can contribute to `combine_sdf` within a probe radius around
/// `(da, db)` given separation threshold `sep = k + 2*eps + margin`.
#[inline]
fn select_blend_meshes(da: f64, db: f64, op: SmoothBoolOp, sep: f64) -> (bool, bool) {
    match op {
        SmoothBoolOp::Union => {
            if da + sep < db {
                (true, false)
            } else if db + sep < da {
                (false, true)
            } else {
                (true, true)
            }
        }
        SmoothBoolOp::Difference => {
            let nb = -db;
            if da > nb + sep {
                (true, false)
            } else if nb > da + sep {
                (false, true)
            } else {
                (true, true)
            }
        }
        SmoothBoolOp::Intersection => {
            if da > db + sep {
                (true, false)
            } else if db > da + sep {
                (false, true)
            } else {
                (true, true)
            }
        }
    }
}

const fn is_connected_q3(sub: u8) -> bool {
    if sub == 0 {
        return true;
    }
    let start = sub.trailing_zeros() as u8;
    let mut vis = 1u8 << start;
    let mut frontier = vis;
    while frontier != 0 {
        let mut next = 0u8;
        let mut f = frontier;
        while f != 0 {
            let c = f.trailing_zeros() as u8;
            f &= f - 1;
            next |= (1u8 << (c ^ 1)) | (1u8 << (c ^ 2)) | (1u8 << (c ^ 4));
        }
        frontier = next & sub & !vis;
        vis |= frontier;
    }
    vis == sub
}

const MANIFOLD_MASK: [bool; 256] = {
    let mut tbl = [false; 256];
    let mut m = 0usize;
    while m < 256 {
        let b = m as u8;
        tbl[m] = b == 0 || b == 255 || (is_connected_q3(b) && is_connected_q3(!b));
        m += 1;
    }
    tbl
};

/// Execute a smooth SDF boolean (`Union`, `Difference`, or `Intersection`) between `a` and `b`
/// with smooth fillet radius `radius`.
///
/// - `voxel_size`: `0.0` selects an automatic resolution from `radius` and bounding-box scale.
/// - Returns a guaranteed watertight, zero-non-manifold (`WT=ok NM=0 B=0`) `PolyMesh`.
///
/// # Errors
/// Returns an error if `radius < 0`, `voxel_size < 0`, either mesh is empty, or the smooth
/// boolean produces an empty solid.
pub fn smooth_boolean(
    a: &PolyMesh,
    b: &PolyMesh,
    op: SmoothBoolOp,
    radius: f64,
    voxel_size: f64,
    op_id: u32,
) -> Result<PolyMesh, String> {
    if !radius.is_finite() || radius < 0.0 {
        return Err(format!(
            "smooth boolean: radius must be finite and >= 0 (got {radius})"
        ));
    }
    if !voxel_size.is_finite() || voxel_size < 0.0 {
        return Err(format!(
            "smooth boolean: voxel_size must be finite and >= 0 (got {voxel_size})"
        ));
    }
    let sdf_a = SdfMesh::build(a)?;
    let sdf_b = SdfMesh::build(b)?;

    // Domain bounds depend on the operation: Difference and Intersection live inside A's bounds!
    let pad = radius * 1.25;
    let domain = match op {
        SmoothBoolOp::Union => Aabb {
            min: sdf_a.bounds.min.min(sdf_b.bounds.min) - Vec3::splat(pad),
            max: sdf_a.bounds.max.max(sdf_b.bounds.max) + Vec3::splat(pad),
        },
        SmoothBoolOp::Difference => Aabb {
            min: sdf_a.bounds.min - Vec3::splat(pad * 0.5),
            max: sdf_a.bounds.max + Vec3::splat(pad * 0.5),
        },
        SmoothBoolOp::Intersection => Aabb {
            min: sdf_a.bounds.min.max(sdf_b.bounds.min) - Vec3::splat(pad),
            max: sdf_a.bounds.max.min(sdf_b.bounds.max) + Vec3::splat(pad),
        },
    };
    let sz = domain.size();
    if sz.x <= 1e-12 || sz.y <= 1e-12 || sz.z <= 1e-12 {
        return Err("smooth boolean: empty domain".into());
    }
    let max_axis = sz.x.max(sz.y).max(sz.z);
    let diag = sz.len();

    let mut h = if voxel_size > 1e-6 {
        voxel_size
    } else if radius > 1e-6 {
        (radius / 2.5).clamp(max_axis / 72.0, diag / 28.0)
    } else {
        diag / 32.0
    };
    if max_axis / h > 96.0 {
        h = max_axis / 96.0;
    }

    let nx = ((sz.x / h).ceil() as usize + 5).max(6);
    let ny = ((sz.y / h).ceil() as usize + 5).max(6);
    let nz = ((sz.z / h).ceil() as usize + 5).max(6);
    let center = domain.center();
    let origin = Vec3::new(
        center.x - 0.5 * ((nx - 1) as f64) * h,
        center.y - 0.5 * ((ny - 1) as f64) * h,
        center.z - 0.5 * ((nz - 1) as f64) * h,
    );

    // 1. Fast exact sign grids via X-scanline parity.
    let in_a = rasterize_inside_grid(&sdf_a.tris, origin, nx, ny, nz, h);
    let in_b = rasterize_inside_grid(&sdf_b.tris, origin, nx, ny, nz, h);

    // 2. Evaluate exact combined SDF on grid points that can affect the zero-isosurface:
    //    any point adjacent to a sign boundary OR inside the smooth blend overlap band.
    let k = radius * 2.0; // so `smin_poly` fillet radius matches intuitive geometric radius `radius`
    let idx3 = |x: usize, y: usize, z: usize| -> usize { (z * ny + y) * nx + x };
    let total = nx * ny * nz;
    let mut phi = vec![0.0f64; total];
    let mut inside = vec![false; total];

    let blend_box = Aabb {
        min: sdf_a.bounds.min.max(sdf_b.bounds.min) - Vec3::splat(k + 2.0 * h),
        max: sdf_a.bounds.max.min(sdf_b.bounds.max) + Vec3::splat(k + 2.0 * h),
    };
    let near_a_box = Aabb {
        min: sdf_a.bounds.min - Vec3::splat(2.0 * h),
        max: sdf_a.bounds.max + Vec3::splat(2.0 * h),
    };
    let near_b_box = Aabb {
        min: sdf_b.bounds.min - Vec3::splat(2.0 * h),
        max: sdf_b.bounds.max + Vec3::splat(2.0 * h),
    };

    let flip_a = compute_neighbor_flip_3d(&in_a, nx, ny, nz);
    let flip_b = compute_neighbor_flip_3d(&in_b, nx, ny, nz);

    // Stage 2a: Determine exact `inside[id] = (phi[id] <= 0.0)` everywhere using capped BVH
    // queries (`quarter_k = 0.25 * k`). Exact `phi[id]` is cached whenever computed and filled
    // lazily in Stage 3b only for grid points adjacent to a post-repair sign change.
    let mut near_mask = vec![false; total];
    let mut phi_exact = vec![false; total];
    let quarter_k_cap = (0.25 * k) * (1.0 + 1e-9) + 1e-12;

    for z in 1..(nz - 1) {
        let pz = origin.z + (z as f64) * h;
        for y in 1..(ny - 1) {
            let py = origin.y + (y as f64) * h;
            for x in 1..(nx - 1) {
                let px = origin.x + (x as f64) * h;
                let p = Vec3::new(px, py, pz);
                let id = idx3(x, y, z);
                let ia = in_a[id];
                let ib = in_b[id];
                let in_blend = aabb_contains(&blend_box, p);
                let near_surf = in_blend
                    || (flip_a[id] != 0 && aabb_contains(&near_a_box, p))
                    || (flip_b[id] != 0 && aabb_contains(&near_b_box, p));

                if !near_surf {
                    let raw_in = match op {
                        SmoothBoolOp::Union => ia || ib,
                        SmoothBoolOp::Difference => ia && !ib,
                        SmoothBoolOp::Intersection => ia && ib,
                    };
                    phi[id] = if raw_in { -10.0 * h } else { 10.0 * h };
                    phi_exact[id] = true;
                    inside[id] = raw_in;
                    continue;
                }
                near_mask[id] = true;

                // Evaluate `inside[id]` with exact algebraic bounds on `smin_poly`:
                //   min(a,b) - k/4 <= smin_poly(a,b,k) <= min(a,b)
                //   |a - b| >= k   ==> smin_poly(a,b,k) == min(a,b)
                let (is_in, exact_val): (bool, Option<f64>) = match op {
                    SmoothBoolOp::Union => {
                        if ia || ib {
                            // min(da, db) <= 0 ==> smin_poly(da, db, k) <= 0 always.
                            (true, None)
                        } else if let Some(da_abs) = sdf_a.unsigned_dist_capped(p, quarter_k_cap) {
                            let b_cap = (da_abs + k) * (1.0 + 1e-9) + 1e-12;
                            if let Some(db_abs) = sdf_b.unsigned_dist_capped(p, b_cap) {
                                let v = combine_sdf(da_abs, db_abs, op, k);
                                (v <= 0.0, Some(v))
                            } else {
                                // db_abs > da_abs + k ==> h_blend == 0 ==> phi == da_abs.
                                (da_abs <= 0.0, Some(da_abs))
                            }
                        } else if let Some(db_abs) = sdf_b.unsigned_dist_capped(p, quarter_k_cap) {
                            let a_cap = (db_abs + k) * (1.0 + 1e-9) + 1e-12;
                            if let Some(da_abs) = sdf_a.unsigned_dist_capped(p, a_cap) {
                                let v = combine_sdf(da_abs, db_abs, op, k);
                                (v <= 0.0, Some(v))
                            } else {
                                (db_abs <= 0.0, Some(db_abs))
                            }
                        } else {
                            // Both da_abs > k/4 and db_abs > k/4 ==> phi > 0 strictly.
                            (false, None)
                        }
                    }
                    SmoothBoolOp::Difference | SmoothBoolOp::Intersection => {
                        let b_pos = match op {
                            SmoothBoolOp::Difference => !ib,
                            SmoothBoolOp::Intersection => ib,
                            SmoothBoolOp::Union => unreachable!(),
                        };
                        if !ia || !b_pos {
                            // max(da, db_eff) >= 0 ==> phi >= 0; only <= 0 if on a zero-dist surface.
                            let on_zero = (!ia && sdf_a.has_point_on_surface(p))
                                || (!b_pos && sdf_b.has_point_on_surface(p));
                            if !on_zero {
                                (false, None)
                            } else {
                                let da_abs = sdf_a.unsigned_dist(p);
                                let db_abs = sdf_b.unsigned_dist(p);
                                let da = if ia { -da_abs } else { da_abs };
                                let db = if ib { -db_abs } else { db_abs };
                                let v = combine_sdf(da, db, op, k);
                                (v <= 0.0, Some(v))
                            }
                        } else if let Some(da_abs) = sdf_a.unsigned_dist_capped(p, quarter_k_cap) {
                            let b_cap = (da_abs + k) * (1.0 + 1e-9) + 1e-12;
                            if let Some(db_abs) = sdf_b.unsigned_dist_capped(p, b_cap) {
                                let da = -da_abs;
                                let db = if ib { -db_abs } else { db_abs };
                                let v = combine_sdf(da, db, op, k);
                                (v <= 0.0, Some(v))
                            } else {
                                // db_abs > da_abs + k ==> h_blend == 0 ==> phi == -da_abs <= 0.
                                (true, Some(-da_abs))
                            }
                        } else if let Some(db_abs) = sdf_b.unsigned_dist_capped(p, quarter_k_cap) {
                            let a_cap = (db_abs + k) * (1.0 + 1e-9) + 1e-12;
                            if let Some(da_abs) = sdf_a.unsigned_dist_capped(p, a_cap) {
                                let da = -da_abs;
                                let db = if ib { -db_abs } else { db_abs };
                                let v = combine_sdf(da, db, op, k);
                                (v <= 0.0, Some(v))
                            } else {
                                (true, Some(-db_abs))
                            }
                        } else {
                            // Both da_abs > k/4 and db_abs > k/4 ==> phi < 0 strictly.
                            (true, None)
                        }
                    }
                };
                if let Some(v) = exact_val {
                    phi[id] = v;
                    phi_exact[id] = true;
                }
                inside[id] = is_in;
            }
        }
    }
    // Keep outer boundary strictly outside (`phi > 0`, `inside = false`) so B=0 is guaranteed.
    for z in 0..nz {
        for y in 0..ny {
            for x in 0..nx {
                if x == 0 || y == 0 || z == 0 || x == nx - 1 || y == ny - 1 || z == nz - 1 {
                    let id = idx3(x, y, z);
                    phi[id] = 10.0 * h;
                    phi_exact[id] = true;
                    inside[id] = false;
                }
            }
        }
    }

    // 3. Monotone Q_3 manifold topology repair (guarantees 0 non-manifold edges & 0 pinch verts).
    let max_passes = (nx + ny + nz).max(64);
    for _ in 0..max_passes {
        let mut changed = false;
        for z in 0..(nz - 1) {
            let z0_in = z >= 1 && z <= nz - 2;
            let z1_in = z < nz - 2;
            for y in 0..(ny - 1) {
                let y0_in = y >= 1 && y <= ny - 2;
                let y1_in = y < ny - 2;
                for x in 0..(nx - 1) {
                    let mut mask = 0u8;
                    if inside[idx3(x, y, z)] {
                        mask |= 1;
                    }
                    if inside[idx3(x + 1, y, z)] {
                        mask |= 2;
                    }
                    if inside[idx3(x, y + 1, z)] {
                        mask |= 4;
                    }
                    if inside[idx3(x + 1, y + 1, z)] {
                        mask |= 8;
                    }
                    if inside[idx3(x, y, z + 1)] {
                        mask |= 16;
                    }
                    if inside[idx3(x + 1, y, z + 1)] {
                        mask |= 32;
                    }
                    if inside[idx3(x, y + 1, z + 1)] {
                        mask |= 64;
                    }
                    if inside[idx3(x + 1, y + 1, z + 1)] {
                        mask |= 128;
                    }
                    if MANIFOLD_MASK[mask as usize] {
                        continue;
                    }
                    let x0_in = x >= 1 && x <= nx - 2;
                    let x1_in = x < nx - 2;
                    let mut interior = 0u8;
                    if x0_in && y0_in && z0_in {
                        interior |= 1;
                    }
                    if x1_in && y0_in && z0_in {
                        interior |= 2;
                    }
                    if x0_in && y1_in && z0_in {
                        interior |= 4;
                    }
                    if x1_in && y1_in && z0_in {
                        interior |= 8;
                    }
                    if x0_in && y0_in && z1_in {
                        interior |= 16;
                    }
                    if x1_in && y0_in && z1_in {
                        interior |= 32;
                    }
                    if x0_in && y1_in && z1_in {
                        interior |= 64;
                    }
                    if x1_in && y1_in && z1_in {
                        interior |= 128;
                    }
                    let avail = interior & !mask;
                    let mut best_add = avail;
                    let mut best_cnt = avail.count_ones() + 1;
                    let mut sub = avail;
                    while sub != 0 {
                        let cnt = sub.count_ones();
                        if cnt <= best_cnt
                            && MANIFOLD_MASK[(mask | sub) as usize]
                            && (cnt < best_cnt || sub < best_add)
                        {
                            best_cnt = cnt;
                            best_add = sub;
                        }
                        sub = (sub - 1) & avail;
                    }
                    if best_add != 0 {
                        if best_add & 1 != 0 {
                            inside[idx3(x, y, z)] = true;
                        }
                        if best_add & 2 != 0 {
                            inside[idx3(x + 1, y, z)] = true;
                        }
                        if best_add & 4 != 0 {
                            inside[idx3(x, y + 1, z)] = true;
                        }
                        if best_add & 8 != 0 {
                            inside[idx3(x + 1, y + 1, z)] = true;
                        }
                        if best_add & 16 != 0 {
                            inside[idx3(x, y, z + 1)] = true;
                        }
                        if best_add & 32 != 0 {
                            inside[idx3(x + 1, y, z + 1)] = true;
                        }
                        if best_add & 64 != 0 {
                            inside[idx3(x, y + 1, z + 1)] = true;
                        }
                        if best_add & 128 != 0 {
                            inside[idx3(x + 1, y + 1, z + 1)] = true;
                        }
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }

    // Stage 3b: Fill exact `phi[id]` only on grid points that are endpoints of a post-repair
    // 6-connected sign-change edge (the only points read by Surface Nets edge interpolation).
    for z in 1..(nz - 1) {
        let pz = origin.z + (z as f64) * h;
        for y in 1..(ny - 1) {
            let py = origin.y + (y as f64) * h;
            let mut last: Option<(f64, f64, f64)> = None;
            for x in 1..(nx - 1) {
                let id = idx3(x, y, z);
                if phi_exact[id] || !near_mask[id] {
                    continue;
                }
                let c = inside[id];
                let on_edge = inside[id - 1] != c
                    || inside[id + 1] != c
                    || inside[id - nx] != c
                    || inside[id + nx] != c
                    || inside[id - nx * ny] != c
                    || inside[id + nx * ny] != c;
                if !on_edge {
                    continue;
                }
                let px = origin.x + (x as f64) * h;
                let p = Vec3::new(px, py, pz);
                let bound = |d: f64, step: f64| (d + step) * (1.0 + 1e-9) + 1e-9 * h;
                let (bound_a, bound_b) = last
                    .map_or((f64::INFINITY, f64::INFINITY), |(lx, da, db)| {
                        (bound(da, px - lx), bound(db, px - lx))
                    });
                let da_abs = sdf_a.unsigned_dist_within(p, bound_a);
                let db_abs = sdf_b.unsigned_dist_within(p, bound_b);
                last = Some((px, da_abs, db_abs));
                let da = if in_a[id] { -da_abs } else { da_abs };
                let db = if in_b[id] { -db_abs } else { db_abs };
                phi[id] = combine_sdf(da, db, op, k);
                phi_exact[id] = true;
            }
        }
    }

    // 4. Surface Nets dual vertex placement + Newton projection onto exact smooth SDF f(p)=0!
    // Reuses one BVH candidate scratch buffer and applies 1-Lipschitz distance/sign bounds across
    // cells, finite-difference probes (distance `eps_g` from `p`), and Newton iterations.
    let mut ray_scratch: Vec<u32> = Vec::with_capacity(64);
    let lipschitz_bound = |d: f64, step: f64| (d + step) * (1.0 + 1e-9) + 1e-9 * h;
    // Sign invariance margin above `eps_g` accounts for the ray-jitter (`~2.7e-9`) in `is_inside_point_with_scratch`.
    let sign_safe_margin = |eps: f64| eps * (1.0 + 1e-6) + 1e-6 * h + 1e-6;

    let mut out = PolyMesh::new();
    out.materials = a.materials.clone();
    let b_mat_offset = out.materials.len() as u16;
    out.materials.extend(b.materials.iter().cloned());
    out.smooth_angle_deg = a.smooth_angle_deg;
    out.weighted_normals = a.weighted_normals;

    let mut cell_vert = vec![u32::MAX; total];
    const CUBE_EDGES: [(usize, usize); 12] = [
        (0, 1),
        (2, 3),
        (4, 5),
        (6, 7),
        (0, 2),
        (1, 3),
        (4, 6),
        (5, 7),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];

    for z in 0..(nz - 1) {
        let pz0 = origin.z + (z as f64) * h;
        for y in 0..(ny - 1) {
            let py0 = origin.y + (y as f64) * h;
            let mut last_a: Option<(Vec3, f64, bool)> = None;
            let mut last_b: Option<(Vec3, f64, bool)> = None;
            for x in 0..(nx - 1) {
                let c_ids = [
                    idx3(x, y, z),
                    idx3(x + 1, y, z),
                    idx3(x, y + 1, z),
                    idx3(x + 1, y + 1, z),
                    idx3(x, y, z + 1),
                    idx3(x + 1, y, z + 1),
                    idx3(x, y + 1, z + 1),
                    idx3(x + 1, y + 1, z + 1),
                ];
                let mut mask = 0u8;
                for (bit, &cid) in c_ids.iter().enumerate() {
                    if inside[cid] {
                        mask |= 1u8 << bit;
                    }
                }
                if mask == 0 || mask == 255 {
                    continue;
                }
                let px0 = origin.x + (x as f64) * h;
                let corners = [
                    Vec3::new(px0, py0, pz0),
                    Vec3::new(px0 + h, py0, pz0),
                    Vec3::new(px0, py0 + h, pz0),
                    Vec3::new(px0 + h, py0 + h, pz0),
                    Vec3::new(px0, py0, pz0 + h),
                    Vec3::new(px0 + h, py0, pz0 + h),
                    Vec3::new(px0, py0 + h, pz0 + h),
                    Vec3::new(px0 + h, py0 + h, pz0 + h),
                ];
                let mut sum = Vec3::ZERO;
                let mut cnt = 0usize;
                for &(ea, eb) in &CUBE_EDGES {
                    if ((mask >> ea) & 1) != ((mask >> eb) & 1) {
                        let fa = phi[c_ids[ea]];
                        let fb = phi[c_ids[eb]];
                        let denom = fa - fb;
                        let t = if denom.abs() > 1e-12 {
                            (fa / denom).clamp(0.05, 0.95)
                        } else {
                            0.5
                        };
                        sum += corners[ea].lerp(corners[eb], t);
                        cnt += 1;
                    }
                }
                let mut p = sum * (1.0 / (cnt as f64));

                // 2 Newton-Raphson projection steps onto exact smooth SDF zero-isosurface (clamped to cell).
                let eps_g = h * 0.05;
                let inv_2eps = 0.5 / eps_g;
                let sign_thresh = sign_safe_margin(eps_g);
                let blend_sep_thresh = k + 2.0 * eps_g * (1.0 + 1e-6) + 1e-9;

                let eval_one = |sdf: &SdfMesh,
                                q: Vec3,
                                prev: &mut Option<(Vec3, f64, bool)>,
                                scratch: &mut Vec<u32>|
                 -> (f64, bool, f64) {
                    let (bound, inside_q) = match *prev {
                        Some((lp, ld, li)) => {
                            let step = (q - lp).len();
                            let m = sign_safe_margin(step);
                            let iq = if ld > m {
                                li
                            } else {
                                sdf.is_inside_point_with_scratch(q, scratch)
                            };
                            (lipschitz_bound(ld, step), iq)
                        }
                        None => (f64::INFINITY, sdf.is_inside_point_with_scratch(q, scratch)),
                    };
                    let d_abs = sdf.unsigned_dist_within(q, bound);
                    *prev = Some((q, d_abs, inside_q));
                    let signed = if inside_q { -d_abs } else { d_abs };
                    (d_abs, inside_q, signed)
                };

                let signed_interval = |prev: Option<(Vec3, f64, bool)>, q: Vec3| -> Option<(f64, f64)> {
                    let (lp, ld, li) = prev?;
                    let step = (q - lp).len();
                    let pad = step * (1.0 + 1e-9) + 1e-9 * h + 1e-9;
                    let s = if li { -ld } else { ld };
                    Some((s - pad, s + pad))
                };

                for _ in 0..2 {
                    // Pick whichever mesh was closer to 0 at its last evaluation so interval
                    // pruning can skip the inactive mesh altogether outside the blend band.
                    let prefer_b = match (last_a, last_b) {
                        (Some((_, la, _)), Some((_, lb, _))) => lb < la,
                        _ => false,
                    };
                    let (f0, opt_a, opt_b) = if !prefer_b {
                            let (da_abs, ia, da) = eval_one(&sdf_a, p, &mut last_a, &mut ray_scratch);
                            let skip_b = signed_interval(last_b, p).is_some_and(|(lo_b, hi_b)| match op {
                                SmoothBoolOp::Union => da + blend_sep_thresh < lo_b,
                                SmoothBoolOp::Intersection => da > hi_b + blend_sep_thresh,
                                SmoothBoolOp::Difference => da > (-lo_b) + blend_sep_thresh,
                            });
                            if skip_b {
                                (da, Some((da_abs, ia)), None)
                            } else {
                                let (db_abs, ib, db) =
                                    eval_one(&sdf_b, p, &mut last_b, &mut ray_scratch);
                                let f0 = combine_sdf(da, db, op, k);
                                let (need_a, need_b) =
                                    select_blend_meshes(da, db, op, blend_sep_thresh);
                                (
                                    f0,
                                    need_a.then_some((da_abs, ia)),
                                    need_b.then_some((db_abs, ib)),
                                )
                            }
                        } else {
                            let (db_abs, ib, db) = eval_one(&sdf_b, p, &mut last_b, &mut ray_scratch);
                            let skip_a = signed_interval(last_a, p).is_some_and(|(lo_a, hi_a)| match op {
                                SmoothBoolOp::Union => db + blend_sep_thresh < lo_a,
                                SmoothBoolOp::Intersection => db > hi_a + blend_sep_thresh,
                                SmoothBoolOp::Difference => (-db) > hi_a + blend_sep_thresh,
                            });
                            if skip_a {
                                let f0 = match op {
                                    SmoothBoolOp::Difference => -db,
                                    SmoothBoolOp::Union | SmoothBoolOp::Intersection => db,
                                };
                                (f0, None, Some((db_abs, ib)))
                            } else {
                                let (da_abs, ia, da) =
                                    eval_one(&sdf_a, p, &mut last_a, &mut ray_scratch);
                                let f0 = combine_sdf(da, db, op, k);
                                let (need_a, need_b) =
                                    select_blend_meshes(da, db, op, blend_sep_thresh);
                                (
                                    f0,
                                    need_a.then_some((da_abs, ia)),
                                    need_b.then_some((db_abs, ib)),
                                )
                            }
                        };

                    if f0.abs() < h * 1e-4 {
                        break;
                    }
                    let mut eval_probe = |q: Vec3| -> f64 {
                        match (opt_a, opt_b) {
                            (Some((da_abs, ia)), None) => {
                                let qa = sdf_a.unsigned_dist_within(q, lipschitz_bound(da_abs, eps_g));
                                let qia = if da_abs > sign_thresh {
                                    ia
                                } else {
                                    sdf_a.is_inside_point_with_scratch(q, &mut ray_scratch)
                                };
                                if qia { -qa } else { qa }
                            }
                            (None, Some((db_abs, ib))) => {
                                let qb = sdf_b.unsigned_dist_within(q, lipschitz_bound(db_abs, eps_g));
                                let qib = if db_abs > sign_thresh {
                                    ib
                                } else {
                                    sdf_b.is_inside_point_with_scratch(q, &mut ray_scratch)
                                };
                                let qdb = if qib { -qb } else { qb };
                                match op {
                                    SmoothBoolOp::Difference => -qdb,
                                    SmoothBoolOp::Union | SmoothBoolOp::Intersection => qdb,
                                }
                            }
                            (Some((da_abs, ia)), Some((db_abs, ib))) => {
                                let qa = sdf_a.unsigned_dist_within(q, lipschitz_bound(da_abs, eps_g));
                                let qia = if da_abs > sign_thresh {
                                    ia
                                } else {
                                    sdf_a.is_inside_point_with_scratch(q, &mut ray_scratch)
                                };
                                let qb = sdf_b.unsigned_dist_within(q, lipschitz_bound(db_abs, eps_g));
                                let qib = if db_abs > sign_thresh {
                                    ib
                                } else {
                                    sdf_b.is_inside_point_with_scratch(q, &mut ray_scratch)
                                };
                                combine_sdf(
                                    if qia { -qa } else { qa },
                                    if qib { -qb } else { qb },
                                    op,
                                    k,
                                )
                            }
                            (None, None) => unreachable!(),
                        }
                    };
                    let gx = (eval_probe(p + Vec3::new(eps_g, 0.0, 0.0))
                        - eval_probe(p - Vec3::new(eps_g, 0.0, 0.0)))
                        * inv_2eps;
                    let gy = (eval_probe(p + Vec3::new(0.0, eps_g, 0.0))
                        - eval_probe(p - Vec3::new(0.0, eps_g, 0.0)))
                        * inv_2eps;
                    let gz = (eval_probe(p + Vec3::new(0.0, 0.0, eps_g))
                        - eval_probe(p - Vec3::new(0.0, 0.0, eps_g)))
                        * inv_2eps;
                    let g = Vec3::new(gx, gy, gz);
                    let g2 = g.len_sq();
                    if g2 < 1e-12 {
                        break;
                    }
                    let step = g * (f0 / g2);
                    let max_step = h * 0.45;
                    let sl = step.len();
                    let clamped_step = if sl > max_step {
                        step * (max_step / sl)
                    } else {
                        step
                    };
                    let cand = p - clamped_step;
                    p = Vec3::new(
                        cand.x.clamp(px0 + h * 0.02, px0 + h * 0.98),
                        cand.y.clamp(py0 + h * 0.02, py0 + h * 0.98),
                        cand.z.clamp(pz0 + h * 0.02, pz0 + h * 0.98),
                    );
                }

                let vi = out.add_vert(p) as u32;
                cell_vert[c_ids[0]] = vi;
            }
        }
    }

    // 5. Emit Surface Nets dual quads across every interior sign-change grid edge.
    let has_mats = !out.materials.is_empty();
    let pick_mat = |verts: &[Vec3], quad: [usize; 4]| -> u16 {
        if !has_mats {
            return 0;
        }
        let c = (verts[quad[0]] + verts[quad[1]] + verts[quad[2]] + verts[quad[3]]) * 0.25;
        let da = sdf_a.unsigned_dist(c);
        let db = sdf_b.unsigned_dist(c);
        if db < da && !b.materials.is_empty() {
            b_mat_offset
        } else {
            0
        }
    };

    let mut emit_quad = |q: [u32; 4], flip: bool| {
        if q.contains(&u32::MAX) {
            return;
        }
        let ring = if flip {
            [q[0] as usize, q[3] as usize, q[2] as usize, q[1] as usize]
        } else {
            [q[0] as usize, q[1] as usize, q[2] as usize, q[3] as usize]
        };
        let mid = pick_mat(&out.verts, ring);
        let fi = out.add_face(
            smallvec![ring[0], ring[1], ring[2], ring[3]],
            op_id,
            Some("smooth"),
        );
        out.faces[fi].mat_id = mid;
    };

    for z in 1..(nz - 1) {
        for y in 1..(ny - 1) {
            for x in 1..(nx - 1) {
                let c0 = inside[idx3(x, y, z)];
                // +X edge
                if x + 1 < nx - 1 {
                    let c1 = inside[idx3(x + 1, y, z)];
                    if c0 != c1 {
                        let q = [
                            cell_vert[idx3(x, y - 1, z - 1)],
                            cell_vert[idx3(x, y, z - 1)],
                            cell_vert[idx3(x, y, z)],
                            cell_vert[idx3(x, y - 1, z)],
                        ];
                        emit_quad(q, !c0);
                    }
                }
                // +Y edge
                if y + 1 < ny - 1 {
                    let c1 = inside[idx3(x, y + 1, z)];
                    if c0 != c1 {
                        let q = [
                            cell_vert[idx3(x - 1, y, z - 1)],
                            cell_vert[idx3(x - 1, y, z)],
                            cell_vert[idx3(x, y, z)],
                            cell_vert[idx3(x, y, z - 1)],
                        ];
                        emit_quad(q, !c0);
                    }
                }
                // +Z edge
                if z + 1 < nz - 1 {
                    let c1 = inside[idx3(x, y, z + 1)];
                    if c0 != c1 {
                        let q = [
                            cell_vert[idx3(x - 1, y - 1, z)],
                            cell_vert[idx3(x, y - 1, z)],
                            cell_vert[idx3(x, y, z)],
                            cell_vert[idx3(x - 1, y, z)],
                        ];
                        emit_quad(q, !c0);
                    }
                }
            }
        }
    }

    if out.faces.is_empty() {
        return Err("smooth boolean produced an empty mesh".into());
    }
    let inv = MeshInvariants::compute(&out);
    if inv.boundary_edges == 0 && inv.signed_volume < 0.0 {
        out.flip_winding();
    }
    let made = SdfMesh::build(&out)?;
    let lost = lost_share(&sdf_a, &sdf_b, op == SmoothBoolOp::Intersection, &made, k, h)
        .max(lost_share(&sdf_b, &sdf_a, op != SmoothBoolOp::Union, &made, k, h));
    if lost > 0.02 {
        let finest = max_axis / 96.0;
        let finer = if h > 1.01 * finest { format!(", set voxel_size={finest:.4}") } else { String::new() };
        return Err(format!(
            "smooth boolean: a wall is too thin for the blend grid (cells of {h:.4}) and would vanish; make it thicker{finer}, or blend a smaller piece and join it on"
        ));
    }
    Ok(out)
}

/// How much of the surface of `part` that a blend with `other` leaves alone is missing from `made`,
/// as a share of its area. A wall thinner than the cells `h` can lie between two grid points.
fn lost_share(part: &SdfMesh, other: &SdfMesh, kept_inside: bool, made: &SdfMesh, k: f64, h: f64) -> f64 {
    /// Triangles looked at; more would slow large meshes down.
    const SAMPLES: usize = 20_000;
    let (mut lost, mut all) = (0.0, 0.0);
    let mut ray = Vec::new();
    for t in part.tris.iter().step_by(part.tris.len() / SAMPLES + 1) {
        let mid = (t[0] + t[1] + t[2]) / 3.0;
        if other.unsigned_dist(mid) <= k + 2.0 * h || other.is_inside_point_with_scratch(mid, &mut ray) != kept_inside {
            continue;
        }
        let area = 0.5 * (t[1] - t[0]).cross(t[2] - t[0]).len();
        all += area;
        if made.unsigned_dist(mid) > 1.5 * h {
            lost += area;
        }
    }
    if all > 0.0 { lost / all } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::{make_box, make_cylinder, make_sphere};

    fn naive_neighbor_flip_3d(grid: &[bool], nx: usize, ny: usize, nz: usize) -> Vec<u8> {
        let mut out = vec![0u8; nx * ny * nz];
        for z in 0..nz {
            for y in 0..ny {
                for x in 0..nx {
                    let c = grid[(z * ny + y) * nx + x];
                    let mut flipped = false;
                    'outer: for dz in -1isize..=1 {
                        let zz = (z as isize + dz).clamp(0, nz as isize - 1) as usize;
                        for dy in -1isize..=1 {
                            let yy = (y as isize + dy).clamp(0, ny as isize - 1) as usize;
                            for dx in -1isize..=1 {
                                let xx = (x as isize + dx).clamp(0, nx as isize - 1) as usize;
                                if grid[(zz * ny + yy) * nx + xx] != c {
                                    flipped = true;
                                    break 'outer;
                                }
                            }
                        }
                    }
                    out[(z * ny + y) * nx + x] = u8::from(flipped);
                }
            }
        }
        out
    }

    #[test]
    fn separable_neighbor_flip_3d_matches_naive_across_shapes_and_boundaries() {
        for (nx, ny, nz) in [(1, 1, 1), (2, 3, 4), (4, 1, 3), (8, 8, 8), (17, 13, 11)] {
            let total = nx * ny * nz;
            // All-false, all-true, single corner impulse, and pseudo-random patterns.
            let patterns: Vec<Vec<bool>> = vec![
                vec![false; total],
                vec![true; total],
                (0..total).map(|i| i == 0 || i == total - 1).collect(),
                (0..total)
                    .map(|i| ((i.wrapping_mul(37).wrapping_add(13)) % 5) < 2)
                    .collect(),
            ];
            for grid in patterns {
                let expected = naive_neighbor_flip_3d(&grid, nx, ny, nz);
                let actual = compute_neighbor_flip_3d(&grid, nx, ny, nz);
                assert_eq!(actual, expected, "mismatch for ({nx},{ny},{nz})");
            }
        }
    }

    #[test]
    fn unsigned_dist_capped_and_surface_contact_match_unbounded() {
        let b = make_box(2.0, 2.0, 2.0, 0);
        let sdf = SdfMesh::build(&b).expect("build sdf");
        let pts = [
            Vec3::new(1.0, 0.0, 0.0),   // exact face
            Vec3::new(1.0, 1.0, 1.0),   // exact corner
            Vec3::new(1.25, 0.0, 0.0),  // 0.25 outside
            Vec3::new(0.5, 0.25, -0.3), // 0.5 inside
            Vec3::new(3.0, 4.0, 5.0),   // far outside
        ];
        for p in pts {
            let exact = sdf.unsigned_dist(p);
            assert_eq!(sdf.has_point_on_surface(p), exact == 0.0, "surface contact at {p:?}");
            for cap in [0.0, 0.1, 0.25, 0.5, 1.0, 10.0] {
                let capped = sdf.unsigned_dist_capped(p, cap);
                if exact <= cap - 1e-12 {
                    assert_eq!(
                        capped.map(f64::to_bits),
                        Some(exact.to_bits()),
                        "capped({cap}) mismatch at {p:?}"
                    );
                } else if exact > cap + 1e-12 {
                    assert_eq!(capped, None, "expected None for cap={cap} < exact={exact} at {p:?}");
                }
            }
        }
    }

    #[test]
    fn select_blend_meshes_prunes_only_outside_support() {
        let sep = 0.65;
        assert_eq!(select_blend_meshes(-0.8, 0.2, SmoothBoolOp::Union, sep), (true, false));
        assert_eq!(select_blend_meshes(0.5, -0.5, SmoothBoolOp::Union, sep), (false, true));
        assert_eq!(select_blend_meshes(0.0, 0.2, SmoothBoolOp::Union, sep), (true, true));
        assert_eq!(select_blend_meshes(0.8, 0.0, SmoothBoolOp::Difference, sep), (true, false));
        assert_eq!(select_blend_meshes(-0.9, -0.1, SmoothBoolOp::Difference, sep), (false, true));
        assert_eq!(select_blend_meshes(0.9, 0.1, SmoothBoolOp::Intersection, sep), (true, false));
        assert_eq!(select_blend_meshes(0.1, 0.9, SmoothBoolOp::Intersection, sep), (false, true));
    }

    #[test]
    fn smooth_boolean_all_ops_produce_valid_solids_with_on_surface_grid_alignment() {
        // Box aligned to integer grid coordinates exercises exact on-surface (`dist == 0`) points.
        let a = make_box(2.0, 2.0, 2.0, 0);
        let b = make_cylinder(0.6, 3.0, 16, 1);
        let s = make_sphere(1.2, 12, 8, 2);
        for (rhs, op) in [
            (&b, SmoothBoolOp::Union),
            (&b, SmoothBoolOp::Difference),
            (&s, SmoothBoolOp::Intersection),
        ] {
            let out = smooth_boolean(&a, rhs, op, 0.2, 0.25, 10).expect("smooth_boolean");
            let inv = MeshInvariants::compute(&out);
            assert!(inv.is_valid_solid(), "op={op:?} invalid: {inv:?}");
            assert!(inv.signed_volume > 0.0, "op={op:?} non-positive volume");
        }
    }
}
