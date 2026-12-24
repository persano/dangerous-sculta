use sculta_core::analytic::AnalyticSurface;
use sculta_core::Scene;
use sculta_lang::pipeline::eval_pipe;

#[test]
fn issue_917_a_slot_in_an_octagon_removes_only_the_slot() {
    let mut s = Scene::new();
    eval_pipe(
        &mut s,
        r#"
        units("mm")
        octagon = regpoly2d(8, 50, rot=22.5) | extrude2d(0, 10)
        slotted = regpoly2d(8, 50, rot=22.5) | extrude2d(0, 10) | cut(box(2, 10, 30, at=(46.194, 0, 5)))
        "#,
    )
    .unwrap();
    let volume = |name: &str| s.get_part(name).unwrap().signed_volume();
    let removed = volume("octagon") - volume("slotted");
    assert!(
        (removed - 100.0).abs() < 0.1,
        "expected 100 mm^3 removed, got {removed}"
    );
    let oct = s.get_part("octagon").unwrap();
    assert!(
        oct.surfaces
            .iter()
            .all(|surf| !matches!(surf, AnalyticSurface::Cylinder { .. })),
        "regular octagon walls should be planar, not cylindrical"
    );
}

#[test]
fn issue_917_half_disc_flat_wall_is_planar() {
    let mut s = Scene::new();
    eval_pipe(
        &mut s,
        r#"
        units("mm")
        half = circle2d(20, segs=32) | cut2d(rect2d(50, 50, at=(-25, 0))) | extrude2d(0, 5)
        "#,
    )
    .unwrap();
    let mesh = s.get_part("half").unwrap();
    let mut saw_flat_plane = false;
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = mesh.face_normal(fi);
        // Flat side wall faces along -X.
        if n.x < -0.99 && n.z.abs() < 0.01 {
            let is_plane = f
                .surface
                .and_then(|sr| mesh.surfaces.get(sr.id as usize))
                .is_some_and(|surf| matches!(surf, AnalyticSurface::Plane { .. }));
            assert!(is_plane, "flat chord wall of half-disc must be Plane, not Cylinder");
            saw_flat_plane = true;
        }
    }
    assert!(saw_flat_plane, "expected to find flat -X wall on half-disc");
}
