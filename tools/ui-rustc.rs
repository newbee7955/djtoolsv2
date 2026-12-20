//! Cargo workspace compiler wrapper for the Windows UI targets only.
//! The GPUI dylib and its clients must import the same Rust standard library.
//! Applying prefer-dynamic globally would also change controllers and workers.
use std::{
    env, fs,
    process::{Command, ExitCode},
};

fn is_shared_crate(name: &str) -> bool {
    matches!(name, "dj_gpui_v1" | "dj_ui" | "view")
}

fn scan_tokens<'a, I: IntoIterator<Item = &'a str>>(tokens: I) -> bool {
    let mut expect_crate = false;
    for tok in tokens {
        let tok = tok.trim_matches('"');
        if expect_crate {
            if is_shared_crate(tok) {
                return true;
            }
            expect_crate = false;
            continue;
        }
        if tok == "--crate-name" {
            expect_crate = true;
        } else if let Some(name) = tok.strip_prefix("--crate-name=") {
            if is_shared_crate(name.trim_matches('"')) {
                return true;
            }
        }
    }
    false
}

fn main() -> ExitCode {
    let mut iter = env::args_os().skip(1);
    let compiler = iter.next().expect("rustc");
    let args: Vec<_> = iter.collect();
    let mut shared = scan_tokens(args.iter().filter_map(|a| a.to_str()));
    if !shared {
        for arg in &args {
            if let Some(path) = arg.to_str().and_then(|s| s.strip_prefix('@')) {
                if let Ok(content) = fs::read_to_string(path) {
                    if scan_tokens(content.lines().map(str::trim)) {
                        shared = true;
                        break;
                    }
                }
            }
        }
    }
    let mut cmd = Command::new(compiler);
    cmd.args(args);
    if shared {
        cmd.arg("-Cprefer-dynamic");
    }
    let result = cmd.status().expect("run Rust compiler");
    ExitCode::from(result.code().unwrap_or(1) as u8)
}
