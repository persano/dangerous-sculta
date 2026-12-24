//! Command-line front end of the diff view, shared by the `sculta-views` binary and by
//! `sculta diff` (sculta-cli built with its `views` feature).
//!
//! Usage:
//!   <prog> diff <before.sculta> <after.sculta> --out diff.png [--sheet]
//!     [--json] [--scene] [--view PRESET|"frame ..."] [--dir X,Y,Z|PRESET] [--target X,Y,Z]
//!     [--frame-width W] [--up X,Y,Z] [--size N|WxH] [--tol T]
//!     [--unit UNIT] [--dialect pipe|compact] [--no-strict] [--no-fs] [--allow-import-dir DIR]

use crate::{diff_meshes, DiffOptions};
use crate::framed::{frame_preset_dir, is_frame_spec, parse_frame_px, Frame};
use sculta_core::render::encode_rgb_png as encode_png;
use sculta_core::{PolyMesh, Scene, SceneError, Unit};
use sculta_lang::{eval_script, Dialect};
use std::path::PathBuf;
use std::process;

/// Print the `diff` help text, naming the program `prog` (`sculta-views` or `sculta`).
pub fn print_diff_help(prog: &str) {
    println!(
        "USAGE:\n\
           {prog} diff <before.sculta> <after.sculta> --out diff.png [OPTIONS]\n\
         \n\
         Renders BEFORE and AFTER through one shared orthographic camera and marks where the\n\
         visible geometry changed: green = added (new or nearer surface), red = removed (gone or\n\
         farther). Prints one summary line: changed pixel fraction and the model-space bounding\n\
         box of the change. Changes hidden behind other geometry from this camera are not seen;\n\
         diff from a second direction to be sure.\n\
         \n\
         OPTIONS:\n\
           --out, -o PNG         Diff image (required)\n\
           --sheet               Write `before | after | diff` side by side instead of the diff alone\n\
           --json                Print the summary as JSON\n\
           --scene               Compare ALL named parts (default: the last-modified part)\n\
           --view VIEW           Camera preset front|back|right|left|top|bottom|iso (default iso)\n\
                                 or a framed-view string \"frame dir=.. target=.. width=.. px=WxH\"\n\
           --dir X,Y,Z|PRESET    View direction, camera -> scene\n\
           --target X,Y,Z        Model point at the image centre (default: centre of both models)\n\
           --frame-width W       Image width in model units (default: fit both models)\n\
           --up X,Y,Z            Screen-up hint (default +Z; +Y looking straight up or down)\n\
           --size N|WxH          Image size in pixels (default 512)\n\
           --tol T               Depth tolerance in model units (default: one pixel's footprint)\n\
           --unit, -u UNIT       Initial model unit m|cm|mm|um|in|ft (default m)\n\
           --dialect pipe|compact\n\
           --no-strict           Do not reject non-manifold results while evaluating\n\
           --no-fs               Disallow load()/import from the filesystem\n\
           --allow-import-dir D  Restrict filesystem imports to D\n\
         \n\
         EXAMPLE:\n\
           {prog} diff v1.sculta v2.sculta --scene --view top --out diff.png\n\
         \n\
         EXIT CODES: 0 ok (changed or not), 1 script/IO error, 2 usage error"
    );
}

fn usage_err(msg: impl AsRef<str>) -> ! {
    eprintln!("ERR: {}", msg.as_ref());
    process::exit(2);
}

struct EvalOpts {
    dialect: Dialect,
    unit: Option<Unit>,
    strict: bool,
    allow_fs: bool,
    fs_root: Option<PathBuf>,
    scene_mode: bool,
}

/// Evaluate one script file into the mesh to compare (empty mesh for an empty scene).
fn eval_mesh(path: &str, o: &EvalOpts) -> Result<PolyMesh, String> {
    let src = std::fs::read_to_string(path).map_err(|e| format!("cannot read '{path}': {e}"))?;
    let mut scene = Scene::new();
    scene.strict_manifold = o.strict;
    scene.allow_fs_import = o.allow_fs;
    scene.fs_import_root = o.fs_root.clone();
    if let Some(u) = o.unit {
        scene.unit = u;
    }
    eval_script(&mut scene, o.dialect, &src).map_err(|e| format!("{path}: {e}"))?;
    let mesh = if o.scene_mode {
        scene.merged_scene_mesh()
    } else {
        scene.merged_mesh(None)
    };
    match mesh {
        Ok(m) => Ok(m),
        Err(SceneError::EmptyScene) => Ok(PolyMesh::new()),
        Err(e) => Err(format!("{path}: {e}")),
    }
}

/// Run the `diff` subcommand. `args[0]` is `"diff"`; the rest are its flags and the two
/// script paths. Exits the process with code 1 (script or I/O error) or 2 (usage error);
/// returns normally on success.
pub fn run_diff(prog: &str, args: &[String]) {
    let mut eval = EvalOpts {
        dialect: Dialect::Pipe,
        unit: None,
        strict: true,
        allow_fs: true,
        fs_root: None,
        scene_mode: false,
    };
    let mut out: Option<PathBuf> = None;
    let mut sheet = false;
    let mut as_json = false;
    let mut view: Option<String> = None;
    let mut frame_flags: Vec<String> = Vec::new();
    let mut size: usize = 512;
    let mut px: Option<(usize, usize)> = None;
    let mut tol: Option<f64> = None;
    let mut files: Vec<String> = Vec::new();

    let mut i = 1;
    while i < args.len() {
        let a = args[i].as_str();
        let val = |i: usize| -> String {
            args.get(i + 1)
                .cloned()
                .unwrap_or_else(|| usage_err(format!("{a} requires a value")))
        };
        match a {
            "-h" | "--help" => {
                print_diff_help(prog);
                return;
            }
            "--out" | "-o" => {
                out = Some(PathBuf::from(val(i)));
                i += 2;
            }
            "--sheet" => {
                sheet = true;
                i += 1;
            }
            "--json" => {
                as_json = true;
                i += 1;
            }
            "--scene" => {
                eval.scene_mode = true;
                i += 1;
            }
            "--view" => {
                view = Some(val(i));
                i += 2;
            }
            "--dir" | "--target" | "--frame-width" | "--ortho-scale" | "--up" => {
                let v = val(i);
                if v.chars().any(char::is_whitespace) {
                    usage_err(format!("{a} value must not contain spaces (use X,Y,Z)"));
                }
                let key = match a {
                    "--dir" => "dir",
                    "--target" => "target",
                    "--up" => "up",
                    _ => "width",
                };
                frame_flags.push(format!("{key}={v}"));
                i += 2;
            }
            "--size" => {
                let v = val(i);
                if v.to_ascii_lowercase().contains('x') {
                    px = Some(
                        parse_frame_px(&v).unwrap_or_else(|e| usage_err(format!("--size: {e}"))),
                    );
                } else {
                    size = v
                        .parse()
                        .ok()
                        .filter(|&n: &usize| n > 0)
                        .unwrap_or_else(|| usage_err(format!("invalid --size '{v}'")));
                }
                i += 2;
            }
            "--tol" => {
                let v = val(i);
                tol = Some(
                    v.parse::<f64>()
                        .ok()
                        .filter(|t| t.is_finite() && *t >= 0.0)
                        .unwrap_or_else(|| usage_err(format!("invalid --tol '{v}'"))),
                );
                i += 2;
            }
            "--unit" | "-u" => {
                eval.unit = Some(Unit::parse(&val(i)).unwrap_or_else(|e| usage_err(e)));
                i += 2;
            }
            "--dialect" | "-d" => {
                eval.dialect = Dialect::parse_name(&val(i)).unwrap_or_else(|e| usage_err(e));
                i += 2;
            }
            "--strict" => {
                eval.strict = true;
                i += 1;
            }
            "--no-strict" => {
                eval.strict = false;
                i += 1;
            }
            "--no-fs" => {
                eval.allow_fs = false;
                i += 1;
            }
            "--allow-import-dir" | "--fs-root" => {
                eval.fs_root = Some(PathBuf::from(val(i)));
                i += 2;
            }
            _ if a.starts_with('-') => {
                usage_err(format!("unknown flag '{a}'. Run `{prog} diff --help`."))
            }
            _ => {
                files.push(a.to_string());
                i += 1;
            }
        }
    }
    if files.len() != 2 {
        usage_err(format!(
            "`{prog} diff` needs exactly two scripts: <before> <after>"
        ));
    }
    let Some(out) = out else {
        usage_err(format!("`{prog} diff` requires `--out diff.png`"));
    };
    // Camera: a framed-view string, a preset name, and/or framing flags.
    let mut spec = String::from("frame");
    if let Some(v) = &view {
        if is_frame_spec(v) {
            spec = v.clone();
        } else if frame_preset_dir(v).is_some() {
            if !frame_flags.iter().any(|f| f.starts_with("dir=")) {
                spec.push_str(" dir=");
                spec.push_str(v);
            }
        } else {
            usage_err(format!(
                "unsupported --view '{v}' for diff (use front|back|right|left|top|bottom|iso or \"frame ...\")"
            ));
        }
    }
    for f in &frame_flags {
        spec.push(' ');
        spec.push_str(f);
    }
    if let Some((w, h)) = px {
        spec.push_str(&format!(" px={w}x{h}"));
    }
    let frame = Frame::parse(&spec).unwrap_or_else(|e| usage_err(e));

    let fail = |msg: String| -> ! {
        if as_json {
            println!("{}", serde_json::json!({ "ok": false, "error": msg }));
        } else {
            eprintln!("ERR: {msg}");
        }
        process::exit(1);
    };

    let before = eval_mesh(&files[0], &eval).unwrap_or_else(|e| fail(e));
    let after = eval_mesh(&files[1], &eval).unwrap_or_else(|e| fail(e));
    let res = diff_meshes(
        &before,
        &after,
        &frame,
        size.clamp(16, 2048),
        &DiffOptions { tol },
    )
    .unwrap_or_else(|e| fail(e));
    let png = if sheet {
        let (w, h, rgb) = res.sheet_rgb();
        encode_png(w, h, &rgb)
    } else {
        encode_png(res.width(), res.height(), &res.diff_rgb)
    }
    .unwrap_or_else(|e| fail(e));
    if let Err(e) = std::fs::write(&out, png) {
        fail(format!("create {}: {e}", out.display()));
    }

    if as_json {
        let mut v = res.to_json();
        if let Some(obj) = v.as_object_mut() {
            obj.insert("ok".into(), serde_json::json!(true));
            obj.insert("out".into(), serde_json::json!(out.display().to_string()));
        }
        println!("{v}");
    } else {
        println!("{}", res.summary_line());
        println!("frame: {}", res.camera.describe());
    }
}
