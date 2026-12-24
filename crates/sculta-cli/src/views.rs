//! `sculta section` and `sculta labels`: diagnostic views for agents that self-correct from renders.
//!
//!   sculta section --plane z=0.25 [--scene|--part NAME] [--size 768] [--out cut.png] [--cutaway cut3d.png] [--view auto] [--json] [file|-]
//!   sculta labels [--scene|--part NAME] [--view iso] [--size 768] [--max-faces 40] [--max-edges 16] [--no-edges] [--out labels.png] [--json] [file|-]
//!
//! Script evaluation flags match `sculta render` (`--dialect`, `--unit`, `--strict/--no-strict`,
//! `--no-fs`, `--allow-import-dir`). Exit codes match `sculta eval`.

use sculta_core::label_view::LabelOptions;
use sculta_core::{Scene, Unit};
use sculta_lang::{eval_script, is_invariant_violation_err, Dialect};
use std::io::{self, Read};
use std::path::PathBuf;
use std::process;

fn usage_err(msg: &str) -> ! {
    eprintln!("ERR: {msg}");
    process::exit(2);
}

fn value<'a>(args: &'a [String], i: usize, what: &str) -> &'a str {
    match args.get(i + 1) {
        Some(v) => v,
        None => usage_err(&format!("{} requires {what}", args[i])),
    }
}

fn write_png(path: &PathBuf, bytes: &[u8], as_json: bool) {
    if let Some(parent) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Err(e) = std::fs::write(path, bytes) {
        fail(&format!("cannot write '{}': {e}", path.display()), as_json);
    }
}

fn fail(msg: &str, as_json: bool) -> ! {
    if as_json {
        println!("{}", serde_json::json!({ "ok": false, "error": msg }));
    } else {
        eprintln!("ERR: {msg}");
    }
    process::exit(1);
}

/// Run `sculta section` / `sculta labels` (`args[0]` is the subcommand). Never returns.
pub fn run(args: &[String]) -> ! {
    let is_section = args[0] == "section";
    let mut dialect = Dialect::Pipe;
    let mut unit: Option<Unit> = None;
    let mut strict = true;
    let mut allow_fs_import = true;
    let mut fs_import_root: Option<PathBuf> = None;
    let mut as_json = false;
    let mut whole_scene = false;
    let mut part: Option<String> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut cutaway_path: Option<PathBuf> = None;
    let mut plane: Option<String> = None;
    let mut view: Option<String> = None;
    let mut size: usize = 768;
    let mut opts = LabelOptions::default();
    let mut in_file: Option<String> = None;

    let mut i = 1;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--dialect" | "-d" => {
                dialect = Dialect::parse_name(value(args, i, "value (pipe|compact)"))
                    .unwrap_or_else(|e| usage_err(&e));
                i += 2;
            }
            "--unit" | "-u" => {
                unit = Some(
                    Unit::parse(value(args, i, "value (m|cm|mm|um|in|ft)"))
                        .unwrap_or_else(|e| usage_err(&e)),
                );
                i += 2;
            }
            "--strict" => {
                strict = true;
                i += 1;
            }
            "--no-strict" => {
                strict = false;
                i += 1;
            }
            "--no-fs" => {
                allow_fs_import = false;
                i += 1;
            }
            "--allow-import-dir" | "--fs-root" => {
                fs_import_root = Some(PathBuf::from(value(args, i, "a directory path")));
                i += 2;
            }
            "--json" => {
                as_json = true;
                i += 1;
            }
            "--scene" => {
                whole_scene = true;
                i += 1;
            }
            "--part" => {
                part = Some(value(args, i, "a part name").to_string());
                i += 2;
            }
            "--out" | "-o" => {
                out_path = Some(PathBuf::from(value(args, i, "a PNG path")));
                i += 2;
            }
            "--size" => {
                let v = value(args, i, "pixel integer");
                size = v.parse().unwrap_or_else(|_| {
                    usage_err(&format!("invalid --size '{v}': expected positive integer"))
                });
                i += 2;
            }
            "--view" => {
                view = Some(value(args, i, "a view name").to_ascii_lowercase());
                i += 2;
            }
            "--plane" if is_section => {
                plane =
                    Some(value(args, i, "a plane (x|y|z[=OFFSET] or NX,NY,NZ@OFFSET)").to_string());
                i += 2;
            }
            "--cutaway" if is_section => {
                cutaway_path = Some(PathBuf::from(value(args, i, "a PNG path")));
                i += 2;
            }
            "--max-faces" if !is_section => {
                let v = value(args, i, "an integer");
                opts.max_faces = v
                    .parse()
                    .unwrap_or_else(|_| usage_err(&format!("invalid --max-faces '{v}'")));
                i += 2;
            }
            "--max-edges" if !is_section => {
                let v = value(args, i, "an integer");
                opts.max_edges = v
                    .parse()
                    .unwrap_or_else(|_| usage_err(&format!("invalid --max-edges '{v}'")));
                i += 2;
            }
            "--no-edges" if !is_section => {
                opts.max_edges = 0;
                i += 1;
            }
            a if a.starts_with('-') && a != "-" => usage_err(&format!(
                "unknown flag '{a}' for `sculta {}`. Run `sculta --help`.",
                args[0]
            )),
            a => {
                if in_file.is_some() {
                    usage_err(&format!(
                        "unexpected extra input file '{a}' (only one script file is accepted)"
                    ));
                }
                in_file = Some(a.to_string());
                i += 1;
            }
        }
    }
    if whole_scene && part.is_some() {
        usage_err("--scene and --part are mutually exclusive");
    }
    for p in out_path.iter().chain(cutaway_path.iter()) {
        let ok = p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("png"));
        if !ok {
            usage_err(&format!("'{}' must be a .png path", p.display()));
        }
    }
    let plane = if is_section {
        match plane {
            Some(p) => Some(p),
            None => usage_err(
                "`sculta section` requires `--plane x|y|z[=OFFSET]` or `--plane NX,NY,NZ@OFFSET`",
            ),
        }
    } else {
        None
    };
    if let Some(p) = &plane {
        if let Err(e) = sculta_core::section_view::PlaneSpec::parse(p) {
            usage_err(&e);
        }
    }
    // Cutaways default to the studio view that sees the cap best; labels default to iso.
    let view = view.unwrap_or_else(|| {
        if is_section {
            "auto".into()
        } else {
            "iso".into()
        }
    });
    opts.view = view.clone();
    opts.size = size;

    let src = match in_file.as_deref() {
        None | Some("-") => {
            let mut buf = String::new();
            if let Err(e) = io::stdin().read_to_string(&mut buf) {
                eprintln!("ERR: stdin read failed: {e}");
                process::exit(1);
            }
            buf
        }
        Some(path) => std::fs::read_to_string(path).unwrap_or_else(|e| {
            eprintln!("ERR: cannot read '{path}': {e}");
            process::exit(1);
        }),
    };
    let mut scene = Scene::new();
    scene.strict_manifold = strict;
    scene.allow_fs_import = allow_fs_import;
    scene.fs_import_root = fs_import_root;
    if let Some(u) = unit {
        scene.unit = u;
    }
    let obs = match eval_script(&mut scene, dialect, &src) {
        Ok(obs) => obs,
        Err(e) => {
            if as_json {
                println!("{}", serde_json::json!({ "ok": false, "error": e }));
            } else {
                eprintln!("ERR: {e}");
            }
            if strict && is_invariant_violation_err(&e) {
                process::exit(3);
            }
            process::exit(1);
        }
    };
    let total_objs = scene.part_names().len() + scene.total_instance_count();
    if !whole_scene && part.is_none() && total_objs > 1 {
        let last = scene.last_part_name().unwrap_or("last");
        eprintln!(
            "NOTE: scene has {total_objs} objects, but this view shows only the last part ('{last}'). Pass --scene for all objects or --part NAME for one."
        );
    }
    let part_ref = part.as_deref();

    let view_json;
    let view_text;
    if let Some(plane) = plane {
        let cut = match scene.section_cut(&plane, part_ref, whole_scene) {
            Ok(c) => c,
            Err(e) => fail(&format!("section failed: {e}"), as_json),
        };
        if let Some(p) = &out_path {
            match sculta_core::section_view::render_section_png(&cut, size) {
                Ok(bytes) => write_png(p, &bytes, as_json),
                Err(e) => fail(&format!("section failed: {e}"), as_json),
            }
        }
        if let Some(p) = &cutaway_path {
            match scene.render_cutaway_png_bytes(&plane, part_ref, whole_scene, size, &view) {
                Ok(bytes) => write_png(p, &bytes, as_json),
                Err(e) => fail(&format!("cutaway failed: {e}"), as_json),
            }
        }
        view_text = cut.summary();
        view_json = serde_json::to_value(&cut).unwrap_or_default();
    } else {
        let sheet = match scene.render_labels(part_ref, whole_scene, &opts) {
            Ok(s) => s,
            Err(e) => fail(&format!("labels failed: {e}"), as_json),
        };
        if let Some(p) = &out_path {
            write_png(p, &sheet.png, as_json);
        }
        view_text = sheet.legend();
        view_json = serde_json::to_value(&sheet).unwrap_or_default();
    }
    if out_path.is_some() || cutaway_path.is_some() {
        scene.mark_rendered();
    }

    if as_json {
        let mut val = serde_json::to_value(&obs).unwrap_or_default();
        if let Some(obj) = val.as_object_mut() {
            obj.insert(
                if is_section {
                    "section".into()
                } else {
                    "labels".into()
                },
                view_json,
            );
        }
        println!("{val}");
    } else {
        println!("{}", obs.text);
        println!("{view_text}");
    }
    if strict && !obs.ok {
        process::exit(3);
    }
    process::exit(0);
}
