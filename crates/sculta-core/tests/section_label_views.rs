//! Section-cut images, cutaways, and labelled views (`section_view`, `label_view`, `scene_views`).

use sculta_core::boolean::BoolOp;
use sculta_core::label_view::LabelOptions;
use sculta_core::math::Vec3;
use sculta_core::section_view::{cut_parts, render_section_png, PlaneSpec};
use sculta_core::selector::{EdgeSelector, FaceSelector};
use sculta_core::{Scene, Unit};

const PNG_SIG: &[u8] = &[0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];

/// 2 x 2 x 1 plate with a r=0.5 through hole, plus a separate 0.4 cube "pin" off to the side.
fn plate_scene() -> Scene {
    let mut s = Scene::new();
    s.add_box("plate", 2.0, 2.0, 1.0, Vec3::ZERO)
        .expect("plate");
    s.add_cyl("hole", 0.5, 3.0, 32, Vec3::ZERO, 'z')
        .expect("hole");
    s.boolean_parts("plate", "hole", BoolOp::Difference, false)
        .expect("cut hole");
    s.add_box("pin", 0.4, 0.4, 0.4, Vec3::new(2.0, 0.0, 0.0))
        .expect("pin");
    s
}

#[test]
fn plane_spec_parses_axis_mid_and_arbitrary_planes() {
    assert_eq!(
        PlaneSpec::parse("z=0.25"),
        Ok(PlaneSpec::Axis {
            axis: 'z',
            offset: Some(0.25)
        })
    );
    assert_eq!(
        PlaneSpec::parse(" Y = -1 "),
        Ok(PlaneSpec::Axis {
            axis: 'y',
            offset: Some(-1.0)
        })
    );
    assert_eq!(
        PlaneSpec::parse("x"),
        Ok(PlaneSpec::Axis {
            axis: 'x',
            offset: None
        })
    );
    assert_eq!(
        PlaneSpec::parse("x=mid"),
        Ok(PlaneSpec::Axis {
            axis: 'x',
            offset: None
        })
    );
    match PlaneSpec::parse("1,1,0@0.5").expect("arbitrary plane") {
        PlaneSpec::Normal { normal, offset } => {
            assert!((normal.len() - 1.0).abs() < 1e-12, "normal is normalized");
            assert!((normal.x - normal.y).abs() < 1e-12 && normal.z == 0.0);
            assert_eq!(offset, 0.5);
        }
        other => panic!("expected a normal plane, got {other:?}"),
    }
    for bad in ["q=1", "z=abc", "0,0,0@1", "1,2@0", "z=inf", ""] {
        assert!(PlaneSpec::parse(bad).is_err(), "'{bad}' must be rejected");
    }
}

#[test]
fn section_reports_exact_area_loops_and_bounds_per_part() {
    let s = plate_scene();
    // Mid-plane z cut through the plate only (the pin spans z -0.2..0.2, so z=0 cuts both).
    let cut = s.section_cut("z=0.3", None, true).expect("cut");
    assert_eq!(cut.parts.len(), 1, "{}", cut.summary());
    assert_eq!(cut.missed.len(), 1, "pin is below z=0.3");
    let plate = &cut.parts[0];
    assert_eq!(plate.name, "plate");
    assert_eq!(plate.loops, 2, "outer square + hole");
    // 32-gon of circumradius 0.5: area = 0.5 * n * r^2 * sin(2pi/n).
    let hole = 0.5 * 32.0 * 0.25 * (2.0 * std::f64::consts::PI / 32.0).sin();
    assert!(
        (plate.area - (4.0 - hole)).abs() < 1e-9,
        "area {}",
        plate.area
    );
    assert!((plate.min[0] + 1.0).abs() < 1e-12 && (plate.max[1] - 1.0).abs() < 1e-12);
    assert!(
        cut.summary().contains("not cut (extent along normal): pin"),
        "{}",
        cut.summary()
    );

    // y=0 front section: the hole splits the plate into two 0.5 x 1 slabs; the pin is cut too.
    let cut = s.section_cut("y=0", None, true).expect("cut y");
    let names: Vec<&str> = cut.parts.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["pin", "plate"]);
    assert_eq!(cut.parts[1].loops, 2);
    assert!(
        (cut.parts[1].area - 1.0).abs() < 1e-9,
        "{}",
        cut.parts[1].area
    );
    assert!((cut.parts[0].area - 0.16).abs() < 1e-9);
    assert_eq!(
        (cut.plane.u_name.as_str(), cut.plane.v_name.as_str()),
        ("x", "z")
    );
}

#[test]
fn arbitrary_plane_section_of_a_cube_matches_the_diagonal_rectangle() {
    let mut s = Scene::new();
    s.add_box("cube", 1.0, 1.0, 1.0, Vec3::ZERO).expect("cube");
    let cut = s.section_cut("1,1,0@0", None, false).expect("diag");
    assert_eq!(cut.parts[0].loops, 1);
    assert!(
        (cut.parts[0].area - std::f64::consts::SQRT_2).abs() < 1e-9,
        "{}",
        cut.parts[0].area
    );
    // Mid-plane default resolves to the bounding-box centre.
    let mid = s.section_cut("x", None, false).expect("mid");
    assert!(mid.plane.offset.abs() < 1e-12 && (mid.parts[0].area - 1.0).abs() < 1e-9);
}

#[test]
fn section_png_is_deterministic_and_misses_are_errors() {
    let s = plate_scene();
    let (a, cut) = s
        .render_section_png_bytes("y=0", None, true, 512)
        .expect("png");
    let (b, _) = s
        .render_section_png_bytes("y=0", None, true, 512)
        .expect("png again");
    assert!(a.starts_with(PNG_SIG));
    assert_eq!(a, b, "same scene, same bytes");
    assert_eq!(
        &a[16..20],
        &512u32.to_be_bytes(),
        "PNG width = requested size"
    );
    assert_eq!(cut.parts.len(), 2);

    let err = s
        .render_section_png_bytes("z=9", None, true, 512)
        .expect_err("plane misses everything");
    assert!(err.to_string().contains("does not cut any part"), "{err}");

    // Library entry point works without a Scene too.
    let m = s.get_part("plate").expect("plate");
    let cut = cut_parts(
        &[("plate".to_string(), m.as_ref())],
        &PlaneSpec::parse("z=0").expect("z"),
        Unit::Millimeter,
    );
    assert_eq!(cut.unit, "mm");
    assert!(render_section_png(&cut, 300)
        .expect("small png")
        .starts_with(PNG_SIG));
}

#[test]
fn cutaway_png_caps_the_cut_and_is_deterministic() {
    let s = plate_scene();
    let a = s
        .render_cutaway_png_bytes("y=0", None, true, 256, "auto")
        .expect("cutaway");
    let b = s
        .render_cutaway_png_bytes("y=0", None, true, 256, "auto")
        .expect("cutaway again");
    assert!(a.starts_with(PNG_SIG));
    assert_eq!(a, b);
    // The cutaway differs from the uncut studio render of the same view.
    let plain = s
        .render_preview_scene_view_bytes(256, "iso")
        .expect("plain");
    assert_ne!(a, plain);
    assert!(s
        .render_cutaway_png_bytes("y=0", None, true, 256, "sideways")
        .is_err());
    assert_eq!(sculta_core::section_view::auto_cutaway_view(Vec3::Z), "iso");
    assert_eq!(
        sculta_core::section_view::auto_cutaway_view(Vec3::new(1.0, 1.0, 0.0).normalized()),
        "front"
    );
}

#[test]
fn selector_conjunctions_and_edge_coordinate_terms_parse() {
    let mut s = Scene::new();
    s.add_box("b", 2.0, 2.0, 2.0, Vec3::ZERO).expect("box");
    let m = s.get_part("b").expect("b");
    let top = FaceSelector::parse_simple("top").expect("top").select(m);
    assert_eq!(
        FaceSelector::parse_simple("top & z>0.5")
            .expect("conj")
            .select(m),
        top
    );
    assert!(FaceSelector::parse_simple("top&z<0")
        .expect("conj")
        .select(m)
        .is_empty());
    assert!(FaceSelector::parse_simple("top&").is_err());
    // 4 top rim edges; the one at x=+1 is selected by a midpoint threshold.
    assert_eq!(
        EdgeSelector::parse_simple("top_rim")
            .expect("rim")
            .select(m)
            .len(),
        4
    );
    assert_eq!(
        EdgeSelector::parse_simple("top_rim&x>0.5")
            .expect("rim+x")
            .select(m)
            .len(),
        1
    );
    assert_eq!(
        EdgeSelector::parse_simple("vertical&y<0")
            .expect("v+y")
            .select(m)
            .len(),
        2
    );
    assert!(EdgeSelector::parse_simple("w>1").is_err());
}

#[test]
fn labels_give_exact_selectors_with_stable_tags_across_views() {
    let s = plate_scene();
    let opts = LabelOptions {
        view: "iso".into(),
        size: 512,
        ..LabelOptions::default()
    };
    let iso = s.render_labels(None, true, &opts).expect("labels");
    let again = s.render_labels(None, true, &opts).expect("labels again");
    assert!(iso.png.starts_with(PNG_SIG));
    assert_eq!(iso.png, again.png);
    assert_eq!(iso.legend(), again.legend());
    assert!(
        !iso.faces.is_empty() && !iso.edges.is_empty(),
        "{}",
        iso.legend()
    );

    // Every listed selector, evaluated as a script would, picks the stated number of faces/edges.
    for f in &iso.faces {
        let m = s.get_part(&f.part).expect("part");
        let n = FaceSelector::parse_simple(&f.selector)
            .expect("face selector parses")
            .select(m)
            .len();
        assert_eq!(n, f.matched, "{}", iso.legend());
        assert_eq!(f.exact, n == f.region_faces, "{}", iso.legend());
    }
    for e in &iso.edges {
        let m = s.get_part(&e.part).expect("part");
        let n = EdgeSelector::parse_simple(&e.selector)
            .expect("edge selector parses")
            .select(m)
            .len();
        assert_eq!(n, e.matched, "{}", iso.legend());
    }
    // The plate's top face is exact and keeps its tag in another view.
    let top = iso
        .faces
        .iter()
        .find(|f| f.part == "plate" && f.normal[2] > 0.99)
        .expect("plate top labelled in iso");
    assert!(top.exact, "{}", iso.legend());
    let back = s
        .render_labels(
            None,
            true,
            &LabelOptions {
                view: "iso_back".into(),
                ..opts
            },
        )
        .expect("iso_back");
    let top_back = back
        .faces
        .iter()
        .find(|f| f.tag == top.tag)
        .expect("same tag in iso_back");
    assert_eq!(top_back.selector, top.selector);
    // Bottom faces only show from below.
    let bottom = s
        .render_labels(
            Some("plate"),
            false,
            &LabelOptions {
                view: "bottom".into(),
                ..opts
            },
        )
        .expect("bottom");
    assert!(
        bottom.faces.iter().any(|f| f.normal[2] < -0.99),
        "{}",
        bottom.legend()
    );
    assert!(s
        .render_labels(
            None,
            false,
            &LabelOptions {
                view: "nadir".into(),
                ..opts
            }
        )
        .is_err());
}
