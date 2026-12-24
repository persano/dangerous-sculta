//! Five small faults ported from milnet01 (FORMA-0102 to FORMA-0106).
use sculta_core::invariants::MeshInvariants;
use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};
fn pipe_err(c: &str) -> String { eval_script(&mut Scene::new(), Dialect::Pipe, c).err().unwrap_or_default() }
#[test]
fn painting_faces_that_do_not_exist_is_reported() {
    let warnings = |code: &str| eval_script(&mut Scene::new(), Dialect::Pipe, code).expect(code).warnings;
    for op in ["mat(\"red\", color=(1,0,0), faces=\"topp\")", "color(1,0,0, faces=\"topp\")", "vcolor((1,0,0), faces=\"topp\")"] {
        let w = warnings(&format!("p = box(1,1,1) | {op}"));
        assert!(w.iter().any(|w| w.contains("faces=\"topp\" matched no faces")), "{op}: {w:?}");
        let w = warnings(&format!("p = box(1,1,1) | {}", op.replace("topp", "top")));
        assert!(!w.iter().any(|w| w.contains("matched no faces")), "{op}: {w:?}");
    }
}

#[test]
fn between_takes_a_slope() {
    let faces = |edges: &str| {
        let mut s = Scene::new();
        eval_script(&mut s, Dialect::Pipe, &format!("p = box(2,2,1) | bevel({edges}, 0.05)")).expect(edges);
        s.get_part("p").expect("part").faces.len()
    };
    // Only the top faces up, at 0 degrees; the sides stand at 90.
    assert_eq!(faces("between(slope(0,10),sides)"), faces("top_rim"));
}

#[test]
fn a_twisted_loop_spreads_its_twist() {
    let ring = |twist: u32| {
        format!(
            "p = sweep([(-1,-1),(1,-1),(1,1),(-1,1)], [(10*cos(2*pi*i/24), 10*sin(2*pi*i/24), 0) for i in range(24)], closed=true, twist={twist})"
        )
    };
    // A seam that jumps back to the untwisted profile shows as one span with long edges.
    for twist in [90, 360] {
        let mut s = Scene::new();
        eval_script(&mut s, Dialect::Pipe, &ring(twist)).expect("ring");
        let part = s.get_part("p").expect("part");
        assert!(MeshInvariants::compute(part).watertight, "twist {twist}");
        let longest = part.faces.iter().flat_map(|f| {
            (0..f.verts.len()).map(move |k| (part.verts[f.verts[k]] - part.verts[f.verts[(k + 1) % f.verts.len()]]).len())
        });
        assert!(longest.fold(0.0, f64::max) < 3.1, "twist {twist}");
    }
    let e = pipe_err(&ring(45));
    assert!(e.contains("back onto itself"), "{e}");
}

#[test]
fn nurbs_needs_a_weight_for_each_point() {
    let e = pipe_err("p = tube(nurbs([(0,0,0),(5,5,0),(10,0,0)], weights=[1]), r=1)");
    assert!(e.contains("one weight for each of its 3 control points (got 1)"), "{e}");
}

#[test]
fn a_plate_may_have_many_holes() {
    let mut s = Scene::new();
    let code = "h = [circle2d(1, at=((i%10)*9-40, (i//10)*9-40)) for i in range(100)]\np = extrude2d(rect2d(100,100), 0, 1, holes=h)";
    eval_script(&mut s, Dialect::Pipe, code).expect("a hundred holes");
    let inv = MeshInvariants::compute(s.get_part("p").expect("part"));
    assert!(inv.watertight && inv.genus == 100, "{inv:?}");
}

