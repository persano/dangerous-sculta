//! A rim bevel on an outline that mixes an arc with straight sides moves no corner that merely lies
//! as far from the arc's axis (wrong-nebula/sculta#983).

use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};

fn chamfer_normals(edges: &str) -> Vec<f64> {
    let src = format!(
        "units(\"mm\")\narc = [(17*cos(pi*i/6),25+17*sin(pi*i/6)) for i in range(7)]\n\
         p = extrude2d([(0,0),(8,11),(10,12),(12,14)] + arc,0,16) | bevel({edges},0.4)"
    );
    let mut scene = Scene::new();
    eval_script(&mut scene, Dialect::Pipe, &src).expect(edges);
    let mesh = scene.get_part("p").expect("part");
    (0..mesh.faces.len()).map(|f| mesh.face_normal(f).z).filter(|z| z.abs() > 0.01 && z.abs() < 0.99).collect()
}

#[test]
fn issue_983_rim_bevel_keeps_every_chamfer_face_on_its_side() {
    for (edges, sign) in [("bottom_rim", -1.0), ("top_rim", 1.0)] {
        let normals = chamfer_normals(edges);
        assert!(normals.len() >= 11, "{edges}: {normals:?}");
        for z in normals {
            assert!((z * sign - 0.5f64.sqrt()).abs() < 0.02, "{edges}: {z}");
        }
    }
}
