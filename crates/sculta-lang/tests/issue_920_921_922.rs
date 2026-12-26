//! Curved sheets: ambiguous face names (#920), ring extrude (#921), false seam warning (#922).
use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};

const FLAT: &str = "_g = [[(0.1*i, 0.1*j, 0) for j in range(5)] for i in range(5)]\n";

fn run(code: &str) -> Result<(Scene, Vec<String>), sculta_lang::LangError> {
    let mut s = Scene::new();
    let obs = eval_script(&mut s, Dialect::Pipe, code)?;
    Ok((s, obs.warnings))
}

fn warns_about(warnings: &[String], needle: &str) -> bool {
    warnings.iter().any(|w| w.contains(needle))
}

#[test]
fn a_direction_name_that_misses_the_faces_tagged_so_warns() {
    for op in ["extrude(front, 0.1)", "bevel(between(front, rim), 0.006)"] {
        let (_, w) = run(&format!("{FLAT}a = sheet(_g, t=0.04) | {op}")).expect(op);
        assert!(warns_about(&w, "\"tag:front\""), "{op}: {w:?}");
    }
    for code in [
        format!("{FLAT}a = sheet(_g, t=0.04) | extrude(\"tag:front\", 0.1)"),
        "a = box(1, 1, 1) | extrude(front, 0.1)".to_string(),
    ] {
        let (_, w) = run(&code).expect(&code);
        assert!(!warns_about(&w, "tag:"), "{code}: {w:?}");
    }
}

#[test]
fn extrude_along_normals_grows_the_rim_all_round() {
    let (s, _) = run("a = box(0.4, 0.4, 0.04) | extrude(sides, 0.05, along=normals)").expect("flat ring");
    let bb = s.get_part("a").expect("part").aabb();
    let (min, max) = (bb.min, bb.max);
    assert!((max.x - min.x - 0.5).abs() < 1e-9 && (max.y - min.y - 0.5).abs() < 1e-9, "{min:?} {max:?}");
    assert!((max.z - min.z - 0.04).abs() < 1e-9);
    let curved = "_g = [[(0.1*i, 0.1*j, 0.05*sin(i*0.7)*cos(j*0.6)) for j in range(6)] for i in range(5)]\n";
    run(&format!("{curved}a = sheet(_g, t=0.04) | extrude(rim, 0.05, along=normals)")).expect("curved ring");
}

#[test]
fn extrude_of_opposed_faces_says_why() {
    let Err(err) = run("a = box(0.4, 0.4, 0.04) | extrude(sides, 0.05)") else { panic!("opposed faces must fail") };
    assert!(err.to_string().contains("along=normals"), "{err}");
}

#[test]
fn subsurf_of_a_curved_sheet_has_no_seam_to_warn_about() {
    let (_, w) = run("_g = [[(0.3*cos(pi*i/7), 0.1*j, -0.3*sin(pi*i/7)) for j in range(5)] for i in range(8)]\na = sheet(_g, t=0.04) | subsurf(levels=2)")
        .expect("sheet");
    assert!(!warns_about(&w, "seam"), "{w:?}");
}

#[test]
fn subsurf_over_a_boolean_seam_still_warns() {
    let (_, w) = run("a = box(2,2,2) | cut(box(1,1,3)) | subsurf(2)").expect("cut box");
    assert!(warns_about(&w, "seam"), "{w:?}");
}
