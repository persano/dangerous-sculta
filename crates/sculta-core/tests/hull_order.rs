use sculta_core::{math::Vec3, ops::convex_hull_points};

#[test]
fn equal_input_gives_equal_hull_buffers() {
    let points = [
        (0., 0., 0.), (2., 0., 0.), (0., 2., 0.), (0., 0., 2.), (2., 2., 0.),
        (2., 0., 2.), (0., 2., 2.), (2., 2., 2.), (0.2, 0.2, 0.2),
    ]
    .map(|(x, y, z)| Vec3::new(x, y, z));
    let run = || {
        let h = convex_hull_points(&points, 1).expect("hull");
        (h.verts, h.faces.into_iter().map(|f| f.verts).collect::<Vec<_>>())
    };
    let first = run();
    for _ in 0..20 {
        assert_eq!(run(), first);
    }
}
