use sculta_views::framed::Frame;
use sculta_core::{PolyMesh, Scene};
use sculta_lang::{eval_script, Dialect};
use sculta_views::{classify, diff_meshes, Change, DiffOptions};

fn mesh_of(src: &str) -> PolyMesh {
    let mut scene = Scene::new();
    eval_script(&mut scene, Dialect::Pipe, src).expect("script evaluates");
    scene.merged_scene_mesh().expect("scene mesh")
}

const BEFORE: &str = "plate = box(4, 2, 0.4)\nboss = cyl(0.3, 0.6, at=(1.0, 0.5, 0.5))\n";
const VANISHED: &str = "plate = box(4, 2, 0.4)\n";
const MOVED: &str = "plate = box(4, 2, 0.4)\nboss = cyl(0.3, 0.6, at=(1.3, 0.5, 0.5))\n";

fn top() -> Frame {
    Frame::parse("frame dir=top px=256").expect("frame")
}

fn assert_near(a: f64, b: f64, tol: f64, what: &str) {
    assert!((a - b).abs() <= tol, "{what}: {a} vs {b} (tol {tol})");
}

#[test]
fn classify_marks_added_and_removed_by_coverage_and_depth() {
    let inf = f32::INFINITY;
    assert_eq!(classify(inf, inf, 0.01), Change::Same);
    assert_eq!(classify(1.0, 1.005, 0.01), Change::Same);
    assert_eq!(classify(inf, 1.0, 0.01), Change::Added);
    assert_eq!(
        classify(1.0, 0.5, 0.01),
        Change::Added,
        "nearer surface is added"
    );
    assert_eq!(classify(1.0, inf, 0.01), Change::Removed);
    assert_eq!(
        classify(0.5, 1.0, 0.01),
        Change::Removed,
        "farther surface means removed material"
    );
}

#[test]
fn identical_scripts_report_no_change() {
    let m = mesh_of(BEFORE);
    let res = diff_meshes(&m, &m, &top(), 512, &DiffOptions::default()).expect("diff");
    assert_eq!(res.changed_px(), 0);
    assert!(res.bbox.is_none());
    assert!(
        res.summary_line().starts_with("diff: no visible change"),
        "{}",
        res.summary_line()
    );
    // Unchanged geometry appears as a washed-out grey render, no overlay colour.
    assert!(res
        .diff_rgb
        .chunks_exact(3)
        .all(|p| p[0] == p[1] && p[1] == p[2]));
}

#[test]
fn vanished_part_is_removed_with_its_model_space_box() {
    let (b, a) = (mesh_of(BEFORE), mesh_of(VANISHED));
    let res = diff_meshes(&b, &a, &top(), 512, &DiffOptions::default()).expect("diff");
    assert_eq!(res.added_px, 0);
    assert!(res.removed_px > 0);
    // Disk of radius 0.3 at the view's px/unit scale.
    let expect_px = std::f64::consts::PI * (0.3 * res.camera.px_per_unit).powi(2);
    assert_near(
        res.removed_px as f64,
        expect_px,
        0.05 * expect_px,
        "removed pixel count",
    );
    let (lo, hi) = res.removed_bbox.expect("removed bbox");
    let px = 1.0 / res.camera.px_per_unit;
    assert_near(lo.x, 0.7, 1.5 * px, "lo.x");
    assert_near(hi.x, 1.3, 1.5 * px, "hi.x");
    assert_near(lo.y, 0.2, 1.5 * px, "lo.y");
    assert_near(hi.y, 0.8, 1.5 * px, "hi.y");
    // Seen from the top, the vanished surface is the boss's top cap at z = 0.8.
    assert_near(lo.z, 0.8, 1e-5, "lo.z");
    assert_near(hi.z, 0.8, 1e-5, "hi.z");
    let line = res.summary_line();
    assert!(
        line.starts_with("diff: changed ") && line.contains("added 0.00%"),
        "{line}"
    );
    assert!(line.contains("bbox=[0.7"), "{line}");
    // Removed pixels are painted red.
    let red = res
        .diff_rgb
        .chunks_exact(3)
        .filter(|p| p[0] > 180 && p[1] < 90)
        .count();
    assert_eq!(red, res.removed_px);
}

#[test]
fn moved_part_shows_both_added_and_removed() {
    let (b, a) = (mesh_of(BEFORE), mesh_of(MOVED));
    let res = diff_meshes(&b, &a, &top(), 512, &DiffOptions::default()).expect("diff");
    assert!(res.added_px > 0 && res.removed_px > 0);
    // Shifted by 0.3 in +X: the crescents on both sides are the same size.
    let ratio = res.added_px as f64 / res.removed_px as f64;
    assert!((0.95..1.05).contains(&ratio), "added/removed = {ratio}");
    let (alo, _) = res.added_bbox.expect("added");
    let (_, rhi) = res.removed_bbox.expect("removed");
    assert!(
        alo.x > 1.0 && rhi.x < 1.3,
        "added starts right of old centre, removed ends left of new centre"
    );
    let (lo, hi) = res.bbox.expect("bbox");
    let px = 1.0 / res.camera.px_per_unit;
    assert_near(lo.x, 0.7, 1.5 * px, "union lo.x");
    assert_near(hi.x, 1.6, 1.5 * px, "union hi.x");
}

#[test]
fn hidden_depth_change_is_detected_without_silhouette_change() {
    // A blind pocket does not change the top-view silhouette, only the depth.
    let before = mesh_of("plate = box(4, 2, 0.4)\n");
    let after = mesh_of("plate = box(4, 2, 0.4) | cut(cyl(0.4, 0.3, at=(0, 0, 0.2)))\n");
    let res = diff_meshes(&before, &after, &top(), 512, &DiffOptions::default()).expect("diff");
    assert_eq!(res.added_px, 0);
    assert!(
        res.removed_px > 0,
        "pocket floor is farther away: removed material"
    );
    let (lo, hi) = res.removed_bbox.expect("removed bbox");
    // The removed surface is the old top face (z = 0.2) over the pocket.
    assert_near(lo.z, 0.2, 1e-5, "z");
    assert_near(hi.z, 0.2, 1e-5, "z");
    assert!(lo.x > -0.45 && hi.x < 0.45, "{lo:?}..{hi:?}");

    // With a tolerance larger than the pocket depth (0.15) the change is ignored.
    let loose = diff_meshes(
        &before,
        &after,
        &top(),
        512,
        &DiffOptions { tol: Some(0.2) },
    )
    .expect("diff");
    assert_eq!(loose.changed_px(), 0);
    assert!(diff_meshes(
        &before,
        &after,
        &top(),
        512,
        &DiffOptions { tol: Some(-1.0) }
    )
    .is_err());
}

#[test]
fn shared_framing_covers_both_versions_and_empty_sides() {
    // The after part lies outside the before part's bounds: framing must cover both.
    let before = mesh_of("a = box(1, 1, 1)\n");
    let after = mesh_of("a = box(1, 1, 1)\nb = box(1, 1, 1, at=(3, 0, 0))\n");
    let res = diff_meshes(
        &before,
        &after,
        &Frame::parse("frame dir=front px=200x100").expect("f"),
        512,
        &DiffOptions::default(),
    )
    .expect("diff");
    assert_eq!((res.width(), res.height()), (200, 100));
    let (lo, hi) = res.added_bbox.expect("added");
    assert!(lo.x > 2.4 && hi.x < 3.6, "{lo:?}..{hi:?}");
    assert_eq!(res.removed_px, 0);
    // Front view sees the -Y faces at y = -0.5.
    assert_near(lo.y, -0.5, 1e-5, "front face y");

    // Everything added from an empty before; error if both are empty.
    let empty = PolyMesh::new();
    let all_new = diff_meshes(&empty, &before, &top(), 512, &DiffOptions::default()).expect("diff");
    assert_eq!(all_new.removed_px, 0);
    assert!(all_new.added_px > 0);
    assert!(diff_meshes(&empty, &empty, &top(), 512, &DiffOptions::default()).is_err());
}

#[test]
fn diff_is_deterministic_and_sheet_is_three_panels() {
    let (b, a) = (mesh_of(BEFORE), mesh_of(MOVED));
    let f =
        Frame::parse("frame dir=-1,1,-0.8 target=1.1,0.5,0.4 width=1.5 px=160x120").expect("frame");
    let r1 = diff_meshes(&b, &a, &f, 512, &DiffOptions::default()).expect("diff");
    let r2 = diff_meshes(&b, &a, &f, 512, &DiffOptions::default()).expect("diff");
    assert_eq!(r1.diff_rgb, r2.diff_rgb);
    assert_eq!(r1.summary_line(), r2.summary_line());
    let (w, h, rgb) = r1.sheet_rgb();
    assert_eq!((w, h), (3 * 160 + 8, 120));
    assert_eq!(rgb.len(), w * h * 3);
    // Right panel is the diff image.
    let x0 = 2 * (160 + 4);
    assert_eq!(
        &rgb[(60 * w + x0) * 3..(60 * w + x0 + 160) * 3],
        &r1.diff_rgb[60 * 160 * 3..61 * 160 * 3]
    );
    let json = r1.to_json();
    assert_eq!(json["changed_px"], r1.changed_px());
    assert_eq!(json["text"], r1.summary_line());
    assert!(json["bbox"]["min"].is_array());
}
