//! Generates one #[test] per construct case (rosy-compiler/tests/constructs),
//! run in-process through `include_rosy!` and compared with the case's
//! `======= expect` section, normalised like `rosy test`.
//!
//! A case is #[ignore]d, with the reason, when it has no expect section or
//! needs a real MPI build or EXTERN kernels (rosy! refuses those).
//!
//! A case that doesn't transpile fails (with the transpiler's error) unless
//! it is listed: a compiler change that breaks a case must not pass quietly.
//!
//! Every runnable case also gets a `__dynamic` variant (every variable typed
//! ANY, the dynamic path), so typed vs dynamic is an ordinary assertion.
//! known_failures.txt lists cases known to fail, typed, dynamic or both, with
//! the reason (usually a bug on rosy-team/rosy#123); they get an empty
//! #[ignore]d test instead, because a case that doesn't compile would break
//! the whole test crate. `ROSY_DYNAMIC_TESTS=0` turns the dynamic variants
//! off; `ROSY_KNOWN_FAILURES=run` runs the listed cases too (to see which
//! pass now).

use rosy_compiler::api::{TranspileOptions, expect_section, source_section, transpile_source};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn cases(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            cases(root, &p, out);
        } else if matches!(p.extension().and_then(|e| e.to_str()), Some("rosy" | "fox")) {
            out.push(p);
        }
    }
}

fn ident(rel: &str) -> String {
    rel.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect()
}

/// A case known to fail typed is skipped dynamically too: the dynamic
/// variant checks the same expected output.
fn typed_known_for_dynamic(
    known: &HashMap<String, (Option<String>, Option<String>)>,
    rel: &str,
    run_known: bool,
) -> Option<String> {
    if run_known {
        return None;
    }
    known.get(rel).and_then(|(t, _)| t.clone())
}

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest.join("../rosy-compiler/tests/constructs");
    println!("cargo:rerun-if-changed={}", root.display());
    println!("cargo:rerun-if-env-changed=ROSY_DYNAMIC_TESTS");
    println!("cargo:rerun-if-env-changed=ROSY_KNOWN_FAILURES");
    let known_path = manifest.join("known_failures.txt");
    println!("cargo:rerun-if-changed={}", known_path.display());
    let dynamic = std::env::var("ROSY_DYNAMIC_TESTS").unwrap_or_default() != "0";
    // `ROSY_KNOWN_FAILURES=run` generates the listed cases as ordinary tests,
    // to see which of them pass now.
    let run_known = std::env::var("ROSY_KNOWN_FAILURES").is_ok_and(|v| v == "run");
    // path -> (typed reason, dynamic reason)
    let mut known: HashMap<String, (Option<String>, Option<String>)> = HashMap::new();
    for line in std::fs::read_to_string(&known_path)
        .unwrap_or_default()
        .lines()
    {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let mut cols = line.splitn(3, '\t');
        let (Some(path), Some(variant), Some(reason)) = (cols.next(), cols.next(), cols.next())
        else {
            panic!("known_failures.txt: expected <path>\\t<typed|dynamic|both>\\t<reason>: {line}");
        };
        let entry = known.entry(path.trim().to_string()).or_default();
        let reason = Some(reason.trim().to_string());
        match variant.trim() {
            "typed" => entry.0 = reason,
            "dynamic" => entry.1 = reason,
            "both" => *entry = (reason.clone(), reason),
            other => panic!("known_failures.txt: unknown variant {other:?} in: {line}"),
        }
    }

    let mut files = Vec::new();
    cases(&root, &root, &mut files);

    let mut code = String::new();
    for path in &files {
        let rel = path
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let name = ident(&rel);
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let include = format!("../rosy-compiler/tests/constructs/{rel}");
        let (typed_known, dynamic_known) = known.get(&rel).cloned().unwrap_or_default();
        let (typed_known, dynamic_known) = if run_known {
            (None, None)
        } else {
            (typed_known, dynamic_known)
        };
        let ignore = |code: &mut String, name: &str, reason: &str| {
            writeln!(code, "#[test]\n#[ignore = {reason:?}]\nfn {name}() {{}}\n").unwrap();
        };

        let Some(expect) = expect_section(&text) else {
            ignore(&mut code, &name, "no `======= expect` section");
            continue;
        };
        match transpile_source(
            source_section(&text),
            Some(path),
            TranspileOptions::default(),
        ) {
            // A case that stops transpiling is a failure, not a skip: a
            // compiler change that breaks it must not pass unnoticed (it hid
            // compiler-breaking mutants). Listed cases are the exception.
            Err(e) => {
                match typed_known {
                    Some(reason) => ignore(&mut code, &name, &reason),
                    None => {
                        let msg = format!("{rel}: doesn't transpile: {e:#}");
                        writeln!(
                            code,
                            "#[test]\nfn {name}() {{\n    panic!(\"{{}}\", {msg:?});\n}}\n"
                        )
                        .unwrap();
                    }
                }
                continue;
            }
            Ok(t) if t.needs_real_mpi => {
                ignore(&mut code, &name, "needs a real MPI build");
                continue;
            }
            Ok(t) if !t.extern_sources.is_empty() => {
                ignore(&mut code, &name, "uses EXTERN kernels");
                continue;
            }
            Ok(_) => {}
        }
        match typed_known {
            Some(reason) => ignore(&mut code, &name, &reason),
            None => writeln!(
                code,
                "#[test]\nfn {name}() {{\n    check({rel:?}, rosy_macros::include_rosy!({include:?}), {expect:?});\n}}\n"
            )
            .unwrap(),
        }
        if dynamic {
            let dname = format!("{name}__dynamic");
            match dynamic_known.or(typed_known_for_dynamic(&known, &rel, run_known)) {
                Some(reason) => ignore(&mut code, &dname, &format!("dynamic path: {reason}")),
                None => writeln!(
                    code,
                    "#[test]\nfn {dname}() {{\n    check({rel:?}, rosy_macros::include_rosy!(dynamic, {include:?}), {expect:?});\n}}\n"
                )
                .unwrap(),
            }
        }
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("construct_tests.rs");
    std::fs::write(out, code).unwrap();
}
