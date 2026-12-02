//! Compile-time provenance for `/api/v1/health` (fleet convention, kanban t_1b5b728e).
//!
//! The deploy-proof card requires `/api/health` to report the SAME commit as the repo HEAD. A file
//! copied into the image cannot answer that (it states what someone intended to ship, not what was
//! compiled), and this app's image is baked — no mount to read. The SOURCE TREE always has the
//! information: cargo compiles from the repo, which is a git checkout, so the commit is embedded in
//! the BINARY and travels with the artifact through every build/ship path.
//!
//! Never guesses: with no git available it emits `unknown`, so a deploy can never look verified
//! while saying nothing. A dirty tree is stated (`-dirty`) rather than smoothed over — a rollback
//! must be visible.
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

fn main() {
    println!("cargo:rerun-if-changed=.git/HEAD");
    println!("cargo:rerun-if-changed=.git/refs/heads/main");
    let commit = git(&["rev-parse", "--short", "HEAD"]).unwrap_or_else(|| "unknown".to_string());
    let dirty = git(&["status", "--porcelain"])
        .map(|s| !s.is_empty())
        .unwrap_or(false);
    let stamp = git(&["log", "-1", "--format=%cI"]).unwrap_or_else(|| "unknown".to_string());
    println!(
        "cargo:rustc-env=BUILD_COMMIT={}{}",
        commit,
        if dirty { "-dirty" } else { "" }
    );
    println!("cargo:rustc-env=BUILD_TIME={stamp}");
}
