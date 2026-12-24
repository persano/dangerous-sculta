//! regpoly2d sides stay flat after a cut; circles still cut as cylinders (ported from 71a94580, milnet01).
use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};
#[test]
fn a_slot_in_a_many_sided_prism_removes_only_the_slot() {
    // Found by a reader of upstream #917: 16 sides pass every check for a circle.
    for (sides, middle, width) in [(16, 49.039264, 0.4), (16, 49.039264, 0.8), (32, 49.759236, 0.1)] {
        let prism = format!("regpoly2d({sides}, 50, rot={}) | extrude2d(0, 10)", 180.0 / f64::from(sides));
        let mut s = Scene::new();
        let code = format!("a = {prism}\nb = {prism} | cut(box({width}, 2, 30, at=({middle}, 0, 5)))");
        eval_script(&mut s, Dialect::Pipe, &code).expect("prism");
        let volume = |name: &str| s.get_part(name).expect("part").signed_volume();
        let (removed, slot) = (volume("a") - volume("b"), width / 2.0 * 2.0 * 10.0);
        assert!((removed - slot).abs() < 0.01 * slot + 0.01, "{sides} sides, {width} wide: removed {removed} of {slot}");
    }
}

#[test]
fn a_circle_outline_still_cuts_as_a_cylinder() {
    let mut s = Scene::new();
    eval_script(&mut s, Dialect::Pipe, "a = circle2d(50, segs=32) | extrude2d(0, 10)").expect("disc");
    let m = s.get_part("a").expect("part");
    assert_eq!(m.faces.iter().filter(|f| f.surface.is_some() && f.verts.len() == 4).count(), 32);
}

