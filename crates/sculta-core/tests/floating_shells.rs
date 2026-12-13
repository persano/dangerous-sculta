//! A part made of shells with real gaps between them reports floating groups; shells that touch or
//! sit within the gap tolerance do not.

use sculta_core::boolean::floating_shell_groups;
use sculta_core::math::Vec3;
use sculta_core::mesh::PolyMesh;
use sculta_core::primitives::make_box;

fn two_boxes(dx: f64) -> PolyMesh {
    let mut a = make_box(1.0, 1.0, 1.0, 0);
    let mut b = make_box(1.0, 1.0, 1.0, 1);
    b.translate(Vec3 { x: dx, y: 0.0, z: 0.0 });
    a.append_mesh(&b);
    a
}

#[test]
fn separated_boxes_float() {
    assert_eq!(floating_shell_groups(&two_boxes(3.0), 1e-3), vec![1, 1]);
}

#[test]
fn touching_boxes_do_not_float() {
    assert_eq!(floating_shell_groups(&two_boxes(1.0), 1e-3), vec![2]);
}

#[test]
fn single_shell_is_one_group() {
    assert_eq!(floating_shell_groups(&make_box(1.0, 1.0, 1.0, 0), 1e-3), vec![1]);
}
