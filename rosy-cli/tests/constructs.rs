//! Runs the construct cases (`rosy-compiler/tests/constructs/**`) under
//! `cargo test`, through the same runner as `rosy test`.
//!
//! Each case is transpiled, compiled and run, and its stdout is compared with
//! its `======= expect` section. Having this under `cargo test` lets CI and
//! mutation testing (`cargo mutants`) see transpiler and runtime changes that
//! the unit tests don't cover.
//!
//! `ROSY_TEST_FILTER=<substring>` runs only the matching cases.

use std::process::Command;

#[test]
fn construct_cases() {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rosy"));
    cmd.arg("test");
    if let Ok(filter) = std::env::var("ROSY_TEST_FILTER") {
        cmd.args(["--filter", &filter]);
    }
    let out = cmd.output().expect("failed to run `rosy test`");
    let log = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "construct cases failed:\n{log}");
}
