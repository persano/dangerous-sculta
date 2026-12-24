use sculta_core::curves::make_extrude_2d_with_holes;
use sculta_core::selector::EdgeSelector;
use sculta_core::Scene;
use std::collections::BTreeSet;

#[test]
fn vertical_bevel_rounds_inner_through_hole_corners() {
    let outer = vec![(-2.0, -2.0), (2.0, -2.0), (2.0, 2.0), (-2.0, 2.0)];
    let hole = vec![(-0.5, -0.5), (-0.5, 0.5), (0.5, 0.5), (0.5, -0.5)];

    for segments in [1, 3] {
        let mesh = make_extrude_2d_with_holes(&outer, std::slice::from_ref(&hole), 0.0, 1.0, 1)
            .expect("holed prism");
        let mut scene = Scene::new();
        scene.strict_manifold = true;
        scene.set_part("part", mesh).expect("valid holed prism");
        let inv = scene
            .bevel("part", &EdgeSelector::Vertical, 0.1, segments)
            .expect("strict vertical bevel");
        assert!(
            inv.is_valid_solid(),
            "bevel produced invalid solid: {inv:?}"
        );
        let beveled = scene.get_part("part").expect("beveled part");

        // Vertical bevel rails retain one vertex at each Z end. Collect distinct XY
        // positions on vertical edges inside the central hole region.
        let mut inner_xy = BTreeSet::new();
        for face in &beveled.faces {
            for i in 0..face.verts.len() {
                let a = face.verts[i];
                let b = face.verts[(i + 1) % face.verts.len()];
                let pa = beveled.verts[a];
                let pb = beveled.verts[b];
                if (pa.z - pb.z).abs() > 0.5
                    && (pa.x - pb.x).abs() < 1e-9
                    && (pa.y - pb.y).abs() < 1e-9
                    && pa.x.abs() < 1.5
                    && pa.y.abs() < 1.5
                {
                    inner_xy.insert((pa.x.to_bits(), pa.y.to_bits()));
                }
            }
        }
        assert!(
            inner_xy.len() > 4,
            "segs={segments}: vertical selector matched the hole's four sharp corners, but they were left unbeveled: {inner_xy:?}"
        );
    }
}
