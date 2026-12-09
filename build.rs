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
//!
//! FRESHNESS (kanban t_c4cb3536): the rerun watch must name the ref THIS checkout points at.
//! Watching only `.git/HEAD` + `.git/refs/heads/main` missed every commit made on a side branch —
//! HEAD keeps the same `ref: refs/heads/<branch>` bytes and `refs/heads/main` does not move — so
//! cargo reused this script's stale output and the binary reported the PREVIOUS commit.
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// Where git actually keeps a file: `.git` is a FILE in a worktree or a submodule, so the literal
/// `.git/<name>` path would watch nothing there. `--git-path` resolves the real location.
fn git_path(name: &str) -> Option<String> {
    git(&["rev-parse", "--git-path", name])
}

fn main() {
    // Watch the resolved symbolic ref (refs/heads/<branch>) in addition to HEAD. A commit on a
    // branch rewrites the loose ref file, which is the only file that moves for a side branch.
    let mut watched: Vec<String> =
        vec![".git/HEAD".to_string(), ".git/refs/heads/main".to_string()];
    if let Some(head) = git_path("HEAD") {
        watched.push(head);
    }
    if let Some(branch_ref) = git(&["symbolic-ref", "-q", "HEAD"]) {
        let loose = git_path(&branch_ref).unwrap_or_else(|| format!(".git/{branch_ref}"));
        // A PACKED ref has no loose file: its value lives in `.git/packed-refs`, which moves on
        // `git pack-refs`/`git gc` even though no branch file changes.
        if !std::path::Path::new(&loose).exists() {
            if let Some(packed) = git_path("packed-refs") {
                watched.push(packed);
            }
        }
        watched.push(loose);
    }
    watched.sort();
    watched.dedup();
    for path in watched {
        println!("cargo:rerun-if-changed={path}");
    }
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
