//! rosy-team/rosy#123 finding 44: `rosy build -d <same folder>` handed back
//! the previous program's binary on file systems with 1-second timestamps.
//! Cargo counts a source as unchanged when its mtime is not newer than its
//! records of the last build (`.fingerprint/rosy-output-*/`); a main.rs
//! written in the same second as the previous build started looked
//! unchanged. Here the records are stamped into the future by hand, which
//! is what a 1-second file system does to a quick rebuild, so the test
//! reproduces it on any file system.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

fn build(dir: &Path, source: &str, binary: &str) -> String {
    let status = Command::new(env!("CARGO_BIN_EXE_rosy"))
        .args(["build", "-d", "out", "-o", binary, source])
        .current_dir(dir)
        .status()
        .expect("run rosy build");
    assert!(status.success(), "rosy build {source} failed");
    let out = Command::new(dir.join(binary))
        .output()
        .expect("run the program");
    assert!(out.status.success(), "{binary} failed");
    String::from_utf8(out.stdout).unwrap()
}

/// Stamp every record of the last build `ahead` into the future, in
/// cargo's old layout (`.fingerprint/rosy-output-*`) or its newer build-dir
/// layout (`build/rosy-output/<hash>/fingerprint`).
fn stamp_last_build(out: &Path, ahead: Duration) -> usize {
    let when = SystemTime::now() + ahead;
    let mut dirs = Vec::new();
    for profile in std::fs::read_dir(out.join("target")).unwrap().flatten() {
        let profile = profile.path();
        if let Ok(units) = std::fs::read_dir(profile.join(".fingerprint")) {
            for unit in units.flatten() {
                if unit
                    .file_name()
                    .to_string_lossy()
                    .starts_with("rosy-output-")
                {
                    dirs.push(unit.path());
                }
            }
        }
        if let Ok(units) = std::fs::read_dir(profile.join("build").join("rosy-output")) {
            for unit in units.flatten() {
                dirs.push(unit.path().join("fingerprint"));
            }
        }
    }
    let mut stamped = 0;
    for dir in dirs {
        let Ok(files) = std::fs::read_dir(dir) else {
            continue;
        };
        for file in files.flatten() {
            std::fs::File::options()
                .write(true)
                .open(file.path())
                .unwrap()
                .set_modified(when)
                .unwrap();
            stamped += 1;
        }
    }
    stamped
}

#[test]
#[ignore = "builds generated programs with cargo (a few minutes the first time); \
            run with `cargo test --release -p rosy-cli -- --ignored`"]
fn a_new_program_in_the_same_folder_is_rebuilt() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("rebuild_same_dir");
    std::fs::create_dir_all(&dir).unwrap();
    for (name, text) in [("a", "PROGRAM A"), ("b", "PROGRAM B")] {
        std::fs::write(
            dir.join(format!("{name}.fox")),
            format!("BEGIN;\nPROCEDURE RUN;\n    WRITE 6 '{text}';\nENDPROCEDURE;\nRUN;\nEND;\n"),
        )
        .unwrap();
    }
    let out = dir.join("out");

    assert_eq!(build(&dir, "a.fox", "a.bin").trim(), "PROGRAM A");
    // The records of A's build are newer than B's main.rs will be.
    assert!(stamp_last_build(&out, Duration::from_secs(5)) > 0);
    assert_eq!(build(&dir, "b.fox", "b.bin").trim(), "PROGRAM B");
    // And back again, the same way.
    stamp_last_build(&out, Duration::from_secs(10));
    assert_eq!(build(&dir, "a.fox", "a.bin").trim(), "PROGRAM A");
    // Control: rebuilding the same program keeps giving it.
    assert_eq!(build(&dir, "a.fox", "a.bin").trim(), "PROGRAM A");
}
