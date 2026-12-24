use std::path::{Path, PathBuf};
use std::process::Command;

fn run(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_sculta-views"))
        .args(args)
        .output()
        .expect("run sculta-views");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn png_size(path: &Path) -> (u32, u32) {
    let png = std::fs::read(path).expect("read PNG");
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"), "not a PNG");
    (
        u32::from_be_bytes(png[16..20].try_into().expect("width")),
        u32::from_be_bytes(png[20..24].try_into().expect("height")),
    )
}

struct TmpDir(PathBuf);

impl TmpDir {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("sculta_views_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(&p).expect("create temp dir");
        Self(p)
    }
    fn write(&self, name: &str, src: &str) -> String {
        let p = self.0.join(name);
        std::fs::write(&p, src).expect("write script");
        p.to_str().expect("utf-8 path").to_string()
    }
    fn path(&self, name: &str) -> String {
        self.0.join(name).to_str().expect("utf-8 path").to_string()
    }
}

impl Drop for TmpDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn diff_cli_reports_vanished_part_and_writes_images() {
    let d = TmpDir::new("cli");
    let before = d.write(
        "before.sculta",
        "plate = box(4, 2, 0.4)\nboss = cyl(0.3, 0.6, at=(1.0, 0.5, 0.5))\n",
    );
    let after = d.write("after.sculta", "plate = box(4, 2, 0.4)\n");
    let out = d.path("diff.png");

    let (code, stdout, stderr) = run(&[
        "diff", &before, &after, "--scene", "--view", "top", "--size", "300x200", "--out", &out,
    ]);
    assert_eq!(code, 0, "{stderr}");
    let mut lines = stdout.lines();
    let summary = lines.next().expect("summary line");
    assert!(
        summary.starts_with("diff: changed ") && summary.contains("added 0.00%"),
        "{summary}"
    );
    assert!(
        summary.contains("bbox=[0.7") && summary.contains(",0.8000]..[1."),
        "{summary}"
    );
    assert!(lines
        .next()
        .expect("frame line")
        .starts_with("frame: dir=[0.0000,0.0000,-1.0000]"));
    assert_eq!(png_size(Path::new(&out)), (300, 200));

    // Same camera via flags, sheet layout, JSON summary.
    let sheet = d.path("sheet.png");
    let (code, stdout, stderr) = run(&[
        "diff", &before, &after, "--scene", "--dir", "top", "--size", "300x200", "--sheet",
        "--json", "--out", &sheet,
    ]);
    assert_eq!(code, 0, "{stderr}");
    let v: serde_json::Value = serde_json::from_str(&stdout).expect("JSON");
    assert_eq!(v["ok"], true);
    assert_eq!(v["added_px"], 0);
    assert!(v["removed_px"].as_u64().expect("removed_px") > 0);
    assert!(v["text"]
        .as_str()
        .expect("text")
        .starts_with("diff: changed"));
    assert_eq!(png_size(Path::new(&sheet)), (3 * 300 + 8, 200));

    // No change: still exit 0, and says so.
    let (code, stdout, _) = run(&["diff", &before, &before, "--scene", "--out", &out]);
    assert_eq!(code, 0);
    assert!(stdout.starts_with("diff: no visible change"), "{stdout}");
}

#[test]
fn diff_cli_errors() {
    let d = TmpDir::new("err");
    let ok = d.write("ok.sculta", "a = box(1, 1, 1)\n");
    let bad = d.write("bad.sculta", "a = box(1, 1,\n");
    let out = d.path("x.png");
    for args in [
        vec!["diff", ok.as_str(), "--out", out.as_str()],
        vec!["diff", ok.as_str(), ok.as_str()],
        vec![
            "diff",
            ok.as_str(),
            ok.as_str(),
            "--view",
            "quad",
            "--out",
            out.as_str(),
        ],
        vec![
            "diff",
            ok.as_str(),
            ok.as_str(),
            "--tol",
            "-1",
            "--out",
            out.as_str(),
        ],
        vec![
            "diff",
            ok.as_str(),
            ok.as_str(),
            "--frame-width",
            "0",
            "--out",
            out.as_str(),
        ],
        vec![
            "diff",
            ok.as_str(),
            ok.as_str(),
            "--bogus",
            "--out",
            out.as_str(),
        ],
        vec!["nope"],
    ] {
        let (code, _, stderr) = run(&args);
        assert_eq!(code, 2, "{args:?}: {stderr}");
        assert!(stderr.starts_with("ERR: "), "{args:?}: {stderr}");
    }
    let (code, _, stderr) = run(&["diff", ok.as_str(), bad.as_str(), "--out", out.as_str()]);
    assert_eq!(code, 1, "{stderr}");
    assert!(stderr.contains("bad.sculta"), "{stderr}");
}
