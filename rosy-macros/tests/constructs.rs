//! The construct cases (rosy-compiler/tests/constructs/**), each run
//! in-process with `include_rosy!` and compared with its `======= expect`
//! section, typed and (as `__dynamic`) with every variable typed ANY. Generated
//! by build.rs; see there and known_failures.txt for the cases known to fail.

/// `rosy test`'s comparison: trailing blanks per line and blank lines at
/// either end don't count.
fn normalize(s: &str) -> String {
    s.lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

fn check(case: &str, got: String, expect: &str) {
    let (g, e) = (normalize(&got), normalize(expect));
    assert!(
        g == e,
        "{case}: stdout mismatch\n--- expected ---\n{e}\n--- got ---\n{g}"
    );
}

include!(concat!(env!("OUT_DIR"), "/construct_tests.rs"));
