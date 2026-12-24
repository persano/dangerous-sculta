//! `sculta section` / `sculta labels`: exit codes, PNG output, and legend selectors that work in scripts.
//! Run with `cargo test -p sculta-cli --features views`.

use std::io::Write;
use std::process::{Command, Stdio};

fn run_sculta(args: &[&str], stdin_data: &str) -> (i32, String, String) {
    let bin = env!("CARGO_BIN_EXE_sculta");
    let mut child = Command::new(bin)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn sculta binary");
    // A usage error exits before reading stdin; the write may then fail with EPIPE.
    if let Err(e) = child
        .stdin
        .as_mut()
        .expect("stdin piped")
        .write_all(stdin_data.as_bytes())
    {
        assert_eq!(e.kind(), std::io::ErrorKind::BrokenPipe, "write stdin: {e}");
    }
    let out = child.wait_with_output().expect("wait for sculta");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[cfg(feature = "views")]
mod with_views {
    use super::run_sculta;
    use std::path::PathBuf;

    fn tmp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("sculta_views_{}_{name}", std::process::id()))
    }

    const CASE: &str = "case = box(4, 3, 1.2, z0=0)\n  | cut(box(3.6, 2.6, 1.2, z0=0.2))\npost = cyl(0.2, 0.9, z0=0.2)\n";

    #[test]
    fn section_writes_png_and_cutaway_and_reports_area() {
        let out = tmp("cut.png");
        let cut3d = tmp("cut3d.png");
        let (code, stdout, stderr) = run_sculta(
            &[
                "section",
                "--scene",
                "--plane",
                "y=0",
                "--size",
                "400",
                "--out",
                out.to_str().unwrap(),
                "--cutaway",
                cut3d.to_str().unwrap(),
                "-",
            ],
            CASE,
        );
        assert_eq!(code, 0, "stderr={stderr}");
        assert!(
            stdout.contains("section y=0 (seen from -y; right=+x up=+z; unit m): parts=2"),
            "{stdout}"
        );
        // Case walls 0.2 thick x 1.2 high twice + floor 3.6 x 0.2 = 1.2; post 0.4 x 0.9 (32-gon, cut through a vertex).
        assert!(stdout.contains("- case: loops=1 area=1.2000"), "{stdout}");
        for p in [&out, &cut3d] {
            let bytes = std::fs::read(p).expect("png written");
            assert!(bytes.starts_with(b"\x89PNG"), "{}", p.display());
            let _ = std::fs::remove_file(p);
        }
        // JSON carries the same report.
        let (code, stdout, _) = run_sculta(
            &["section", "--scene", "--plane", "z=0.7", "--json", "-"],
            CASE,
        );
        assert_eq!(code, 0);
        let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("json");
        assert_eq!(
            v["section"]["parts"].as_array().map(|a| a.len()),
            Some(2),
            "{stdout}"
        );
    }

    #[test]
    fn section_usage_and_miss_exit_codes() {
        let (code, _, stderr) = run_sculta(&["section", "-"], CASE);
        assert_eq!(code, 2, "missing --plane: {stderr}");
        let (code, _, _) = run_sculta(&["section", "--plane", "w=1", "-"], CASE);
        assert_eq!(code, 2);
        let (code, _, _) = run_sculta(&["section", "--plane", "z", "--out", "cut.svg", "-"], CASE);
        assert_eq!(code, 2, "--out must be .png");
        let (code, _, _) = run_sculta(&["labels", "--plane", "z", "-"], CASE);
        assert_eq!(code, 2, "--plane is section-only");
        let miss = tmp("miss.png");
        let (code, _, stderr) = run_sculta(
            &[
                "section",
                "--scene",
                "--plane",
                "z=50",
                "--out",
                miss.to_str().unwrap(),
                "-",
            ],
            CASE,
        );
        assert_eq!(code, 1);
        assert!(stderr.contains("does not cut any part"), "{stderr}");
    }

    /// Take two tags from the legend and use their selectors in script operations.
    #[test]
    fn label_legend_selectors_drive_extrude_and_bevel() {
        let png = tmp("labels.png");
        let (code, legend, stderr) = run_sculta(
            &[
                "labels",
                "--part",
                "case",
                "--out",
                png.to_str().unwrap(),
                "-",
            ],
            CASE,
        );
        assert_eq!(code, 0, "{stderr}");
        assert!(std::fs::read(&png)
            .expect("labels png")
            .starts_with(b"\x89PNG"));
        let _ = std::fs::remove_file(&png);
        let sel_of = |line: &str| {
            line.split("sel=\"")
                .nth(1)
                .and_then(|r| r.split('"').next())
                .map(str::to_string)
        };
        // The outer +x wall: a face tag whose normal is +x and whose selector is exact.
        let face_line = legend
            .lines()
            .find(|l| {
                l.contains(" face sel=")
                    && l.contains("n=(1.000,0.000,0.000)")
                    && l.contains(" exact ")
                    && l.contains("c=(2.000")
            })
            .unwrap_or_else(|| panic!("no exact +x face tag:\n{legend}"));
        let face_sel = sel_of(face_line).expect("face selector");
        // The top edge along y at x=+2.
        let edge_line = legend
            .lines()
            .find(|l| {
                l.contains(" edge sel=")
                    && l.contains("mid=(2.000,0.000,1.200)")
                    && l.contains(" exact ")
            })
            .unwrap_or_else(|| panic!("no exact outer top edge tag:\n{legend}"));
        let edge_sel = sel_of(edge_line).expect("edge selector");

        let script = format!("{CASE}case = case | extrude(\"{face_sel}\", 0.5)\n");
        let (code, out, err) = run_sculta(&["eval", "-"], &script);
        assert_eq!(code, 0, "{err}");
        assert!(
            out.contains("size=[4.50,3.00,1.20]"),
            "extrude of {face_sel} should grow x by 0.5:\n{out}"
        );

        let script = format!("{CASE}case = case | bevel(\"{edge_sel}\", 0.1)\n");
        let (code, out, err) = run_sculta(&["eval", "-"], &script);
        assert_eq!(code, 0, "{err}");
        assert!(
            // Our boolean leaves this straight edge as 3 collinear segments, so 3 bevel faces.
            out.contains("bevel(3)"),
            "bevel of {edge_sel} should add one bevel face:\n{out}\n{err}"
        );
    }

    #[test]
    fn diff_subcommand_comes_from_sculta_views() {
        let before = tmp("before.sculta");
        let after = tmp("after.sculta");
        let out = tmp("diff.png");
        std::fs::write(&before, CASE).expect("write before");
        std::fs::write(
            &after,
            "case = box(4, 3, 1.2, z0=0)
",
        )
        .expect("write after");
        let (code, stdout, stderr) = run_sculta(
            &[
                "diff",
                before.to_str().expect("utf-8"),
                after.to_str().expect("utf-8"),
                "--scene",
                "--view",
                "top",
                "--sheet",
                "--out",
                out.to_str().expect("utf-8"),
            ],
            "",
        );
        assert_eq!(code, 0, "{stderr}");
        assert!(stdout.starts_with("diff: changed "), "{stdout}");
        assert!(stdout.contains("frame: dir="), "{stdout}");
        assert!(std::fs::read(&out)
            .expect("png")
            .starts_with(&[0x89, b'P', b'N', b'G']));
        let (code, stdout, _) = run_sculta(&["diff", "--help"], "");
        assert_eq!(code, 0);
        assert!(stdout.contains("sculta diff <before.sculta>"), "{stdout}");
        for p in [before, after, out] {
            let _ = std::fs::remove_file(p);
        }
    }
}

#[cfg(not(feature = "views"))]
#[test]
fn views_subcommands_explain_the_missing_feature() {
    for cmd in ["section", "labels", "diff"] {
        let (code, _, stderr) = run_sculta(
            &[cmd, "-"],
            "a = box(1, 1, 1)
",
        );
        assert_eq!(code, 2, "{stderr}");
        assert!(stderr.contains("--features views"), "{stderr}");
    }
}
