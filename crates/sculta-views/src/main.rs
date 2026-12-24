//! sculta-views: opt-in agent feedback views for Sculta.
//!
//! Usage:
//!   sculta-views diff <before.sculta> <after.sculta> --out diff.png [--sheet] [--json]
//!     [--scene] [--view PRESET|"frame ..."] [--dir X,Y,Z|PRESET] [--target X,Y,Z]
//!     [--frame-width W] [--up X,Y,Z] [--size N|WxH] [--tol T]
//!     [--unit UNIT] [--dialect pipe|compact] [--no-strict] [--no-fs] [--allow-import-dir DIR]
//!
//! The same command is `sculta diff` in a sculta-cli built with `--features views`.

use sculta_views::cli::{print_diff_help, run_diff};
use std::process;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None | Some("-h" | "--help" | "help") => {
            println!("sculta-views {VERSION} — opt-in agent feedback views for Sculta\n");
            print_diff_help("sculta-views");
        }
        Some("version" | "--version" | "-V") => println!("sculta-views {VERSION}"),
        Some("diff") => run_diff("sculta-views", &args),
        Some(other) => {
            eprintln!("ERR: unknown subcommand '{other}'. Run `sculta-views --help`.");
            process::exit(2);
        }
    }
}
