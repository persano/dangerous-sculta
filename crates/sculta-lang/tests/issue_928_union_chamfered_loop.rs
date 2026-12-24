use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};

// A chamfered rectangle has all 8 corners on one circle; it must not be tagged as a cylinder.
#[test]
fn union_of_two_chamfered_halves_adds_no_material() {
    let mut s = Scene::new();
    eval_script(
        &mut s,
        Dialect::Pipe,
        "units(\"mm\")\ns = [(-55,-60),(55,-60),(60,-55),(60,55),(55,60),(-55,60),(-60,55),(-60,-55)]\ntop = extrude2d(s,9.2,12)\nbottom = extrude2d(s,-9.2,9.2) | cut(cyl(57,30,segs=96,z0=-15))\njoined = extrude2d(s,9.2,12) | add([extrude2d(s,-9.2,9.2) | cut(cyl(57,30,segs=96,z0=-15))])",
    )
    .unwrap();
    let volume = |name: &str| s.get_part(name).unwrap().signed_volume();
    let extra = volume("joined") - volume("top") - volume("bottom");
    assert!(extra.abs() < 1.0, "union changed the volume by {extra}");
}
