//! Stamps the binary with its release version and the commit it was built from,
//! and rebuilds it when a migration changes.
//!
//! Both end up in `/api/health` and in the web app's sidebar, which is what you
//! read when someone asks "which build is running on the NAS?".

use std::path::Path;
use std::process::Command;
use std::{env, fs};

fn main() {
    // `sqlx::migrate!` embeds these, so a new or changed migration rebuilds.
    println!("cargo:rerun-if-changed=migrations");

    let version_file = Path::new("../VERSION");
    println!("cargo:rerun-if-changed={}", version_file.display());
    let version = fs::read_to_string(version_file)
        .map(|contents| contents.trim().to_owned())
        .unwrap_or_else(|_| "unknown".into());
    println!("cargo:rustc-env=LUX_VERSION={version}");

    // Container builds have no `.git`, so they pass the commit in instead.
    println!("cargo:rerun-if-env-changed=LUX_COMMIT");
    let commit = env::var("LUX_COMMIT")
        .ok()
        .filter(|commit| !commit.is_empty())
        .or_else(git_commit)
        .unwrap_or_else(|| "unknown".into());
    println!("cargo:rustc-env=LUX_COMMIT={commit}");
}

fn git_commit() -> Option<String> {
    // Re-run when HEAD moves: `HEAD` changes on checkout, a branch ref on commit.
    for path in ["HEAD", "refs/heads", "packed-refs"] {
        if let Some(path) = git(&["rev-parse", "--git-path", path])
            && Path::new(&path).exists()
        {
            println!("cargo:rerun-if-changed={path}");
        }
    }

    git(&["rev-parse", "--short", "HEAD"])
}

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }

    String::from_utf8(output.stdout)
        .ok()
        .map(|stdout| stdout.trim().to_owned())
}
