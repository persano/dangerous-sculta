use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};

#[test]
fn strict_unions_preserve_point_and_edge_contacts() {
    let cases = [
        (
            // Two boxes that share the corner (1.5, 0.75, 1): 3 * 1.5 * 2 + 0.5 * 1 * 1.5.
            "p = box(3, 1.5, 2) | add(box(0.5, 1, 1.5), at=(1.75, 1.25, 1.75))",
            9.75,
            0,
            [2.0, 1.75, 2.5],
        ),
        (
            // The corner line of a 48-gon at x = 1.5 lies in a box face: 24 r^2 sin(2 pi / 48) h + 7.5.
            "p = cyl(1.5, 2, segs=48) | add(box(1, 2.5, 3), at=(2, 0.5, 0))",
            7.5 + 24.0 * 2.25 * (std::f64::consts::TAU / 48.0).sin() * 2.0,
            0,
            [2.5, 1.75, 1.5],
        ),
        (
            // Four edges of a square prism in the middles of a frame's inner walls:
            // (5^2 - 3^2) * 1.5 + 2 * 1.5^2 * 1.
            "p = box(5, 5, 1.5) | cut(box(3, 3, 2)) | add(cyl(1.5, 1, segs=4))",
            28.5,
            1,
            [2.5, 2.5, 0.75],
        ),
    ];
    for (src, ideal, genus, max) in cases {
        let mut scene = Scene::new();
        scene.strict_manifold = true;
        let obs = eval_script(&mut scene, Dialect::Pipe, src).unwrap();
        let part = &obs.parts["p"];
        assert!(obs.ok && part.watertight && part.consistent_winding, "{src}");
        assert_eq!(part.components, 2, "{src}");
        assert_eq!(part.genus, genus, "{src}");
        assert_eq!(part.bbox_max, max, "{src}");
        assert!((part.volume - ideal).abs() < 1e-9, "{src}: {}", part.volume);
    }
}

#[test]
fn issue_995_disjoint_tools_do_not_refine_cylinder_walls() {
    let cylinder = "cyl(1,2,segs=16)";
    let tilted = "box(0.4,2,2) | rot(0,-11.25,0) | move(1.21,0,1)";
    for (part, tool) in [
        (cylinder, "box(2,2,2,at=(1.7,0,2.7))"),
        (cylinder, "box(2,2,2,at=(1.99,0,2))"),
        (cylinder, tilted),
        ("cyl(1,2,segs=16) | rot(0,0,11.25)", tilted),
        (
            "tube([(5,0,10),(6,-2,0),(3,-4,-8),(-6,-5,-6)],r=1.4)",
            "box(10,14,12) | bevel(all,2,2) | rot(0,21,0) | move(0,-11,0)",
        ),
    ] {
        let mut scene = Scene::new();
        scene.strict_manifold = true;
        let src = format!(
            "units(\"cm\")\na = {part}\nb = {tool}\nc = a | cut(b)\nu = a | union(b)\nv = b | union(a)"
        );
        let obs = eval_script(&mut scene, Dialect::Pipe, &src).expect("strict booleans");
        let (a, b, c) = (&obs.parts["a"], &obs.parts["b"], &obs.parts["c"]);
        assert_eq!(c.verts, a.verts, "{src}");
        assert!((c.volume - a.volume).abs() < 1e-9, "{src}");
        for name in ["u", "v"] {
            assert!(
                (obs.parts[name].volume - (a.volume + b.volume)).abs() < 1e-9,
                "{name}: {src}"
            );
        }
    }
}

#[test]
fn issue_995_only_refine_for_pockets_in_the_added_material() {
    // The pocket fits inside the original 16-gon at 0 degrees. After half a facet
    // of rotation, it lies entirely between the chord and the finer wall.
    for (angle, segments, z) in [(0.0, 16, 1), (11.25, 32, 1), (11.25, 32, 0)] {
        let mut scene = Scene::new();
        scene.strict_manifold = true;
        let src = format!(
            "base = cyl(1,2,segs={segments}) | rot(0,0,{angle})\n\
             c = cyl(1,2,segs=16) | rot(0,0,{angle}) | cut(box(0.01,0.02,1,at=(0.99,0,{z})))"
        );
        let obs = eval_script(&mut scene, Dialect::Pipe, &src).expect("strict pocket cut");
        let removed = obs.parts["base"].volume - obs.parts["c"].volume;
        let depth = if z == 0 { 1.0 } else { 0.5 };
        assert!(
            (removed - 0.01 * 0.02 * depth).abs() < 1e-9,
            "{src}: {removed}"
        );
    }
}
