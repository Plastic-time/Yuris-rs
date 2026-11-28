//! `yuris`: command-line tools for YU-RIS game files.

use std::process::ExitCode;

const USAGE: &str = "usage: yuris <command> [args]\n\ncommands are added milestone by milestone; none are available yet.";

fn main() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}
