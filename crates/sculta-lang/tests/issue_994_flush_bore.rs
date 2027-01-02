use sculta_core::spatial::{classify_contact, ContactKind};
use sculta_core::Scene;
use sculta_lang::pipeline::eval_pipe;

#[test]
fn issue_994_flush_bore_is_flush_contact_and_real_overlap_is_intersecting() {
    let mut s = Scene::new();
    eval_pipe(
        &mut s,
        r#"
        units("cm")
        a = cyl(6,30,segs=16)|rot(0,90,0)|move(9,0,0)|cut(box(14,14,14)|bevel(all,2,2)|move(0,4,0))
        b = box(24,20,20)|cut(cyl(6,30,segs=16)|rot(0,90,0)|move(9,0,0))
        over_rod = cyl(6.1,30,segs=16)|rot(0,90,0)|move(9,0,0)
        "#,
    )
    .unwrap();
    let a = s.get_part("a").unwrap();
    let b = s.get_part("b").unwrap();
    let over_rod = s.get_part("over_rod").unwrap();

    let (kind, dist) = classify_contact(a, b, 0.01, None);
    assert_eq!(kind, ContactKind::FlushContact, "expected FlushContact, got {kind:?} (dist={dist})");

    let (kind_over, _) = classify_contact(over_rod, b, 0.01, None);
    assert_eq!(kind_over, ContactKind::Intersecting, "genuine penetration should still report Intersecting");
}
