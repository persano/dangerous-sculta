use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};

fn flickers(post: &str) -> bool {
    let src = format!(
        "units(\"m\")\nwall = box(4, 0.3, 3, at=(0, 0, 1.5)) | mat(\"plaster\", color=(0.9,0.82,0.66))\n{post}"
    );
    let mut s = Scene::new();
    eval_script(&mut s, Dialect::Pipe, &src).expect("script");
    s.lint(Default::default()).findings.iter().any(|f| f.code == "COPLANAR_FACES")
}

#[test]
fn a_shared_face_plane_of_two_colours_is_reported() {
    let timber = "| mat(\"timber\", color=(0.33,0.19,0.1))";
    assert!(flickers(&format!("post = box(0.3, 0.4, 3.02, at=(1.85, 0, 1.5)) {timber}")));
    // moved out of the plane, stacked on top, or painted alike: nothing to flicker
    assert!(!flickers(&format!("post = box(0.3, 0.4, 3.02, at=(1.87, 0, 1.5)) {timber}")));
    assert!(!flickers(&format!("post = box(0.3, 0.3, 1, at=(0, 0, 3.5)) {timber}")));
    assert!(!flickers("post = box(0.3, 0.4, 3.02, at=(1.85, 0, 1.5)) | mat(\"plaster2\", color=(0.9,0.82,0.66))"));
}
