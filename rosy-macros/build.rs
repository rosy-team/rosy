//! Generates one #[test] per construct case (rosy-compiler/tests/constructs),
//! run in-process through `include_rosy!` and compared with the case's
//! `======= expect` section, normalised like `rosy test`.
//!
//! A case is #[ignore]d, with the reason, when it has no expect section,
//! doesn't transpile, or needs a real MPI build or EXTERN kernels (rosy!
//! refuses those).
//!
//! Every runnable case also gets a `__dynamic` variant (every variable typed
//! ANY, the dynamic path), so typed vs dynamic is an ordinary assertion.
//! Cases listed in dynamic_known_failures.txt get an empty #[ignore]d
//! variant with the reason instead: a case that doesn't compile dynamically
//! would break the whole test crate. `ROSY_DYNAMIC_TESTS=0` turns the
//! variants off; `ROSY_DYNAMIC_TESTS=all` generates them for the listed
//! cases too (to see which of them pass now).

use rosy_compiler::api::{TranspileOptions, expect_section, source_section, transpile_source};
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

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest.join("../rosy-compiler/tests/constructs");
    println!("cargo:rerun-if-changed={}", root.display());
    println!("cargo:rerun-if-env-changed=ROSY_DYNAMIC_TESTS");
    let known_path = manifest.join("dynamic_known_failures.txt");
    println!("cargo:rerun-if-changed={}", known_path.display());
    let mode = std::env::var("ROSY_DYNAMIC_TESTS").unwrap_or_default();
    let dynamic = mode != "0";
    let all_dynamic = mode == "all";
    let known: std::collections::HashMap<String, String> = std::fs::read_to_string(&known_path)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_once('\t'))
        .map(|(p, r)| (p.trim().to_string(), r.trim().to_string()))
        .collect();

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
        let skip = match expect_section(&text) {
            None => Some("no `======= expect` section".to_string()),
            Some(_) => match transpile_source(
                source_section(&text),
                Some(path),
                TranspileOptions::default(),
            ) {
                Err(e) => Some(format!("doesn't transpile: {}", e.root_cause())),
                Ok(t) if t.uses_mpi => Some("needs a real MPI build".into()),
                Ok(t) if !t.extern_sources.is_empty() => Some("uses EXTERN kernels".into()),
                Ok(_) => None,
            },
        };
        match skip {
            Some(reason) => {
                writeln!(code, "#[test]\n#[ignore = {reason:?}]\nfn {name}() {{}}\n").unwrap();
            }
            None => {
                let expect = expect_section(&text).unwrap();
                writeln!(
                    code,
                    "#[test]\nfn {name}() {{\n    check({rel:?}, rosy_macros::include_rosy!({include:?}), {expect:?});\n}}\n"
                )
                .unwrap();
                match known.get(&rel) {
                    Some(reason) if dynamic && !all_dynamic => {
                        let reason = format!("dynamic path: {reason}");
                        writeln!(code, "#[test]\n#[ignore = {reason:?}]\nfn {name}__dynamic() {{}}\n")
                            .unwrap();
                    }
                    _ if dynamic => {
                        writeln!(
                            code,
                            "#[test]\nfn {name}__dynamic() {{\n    check({rel:?}, rosy_macros::include_rosy!(dynamic, {include:?}), {expect:?});\n}}\n"
                        )
                        .unwrap();
                    }
                    _ => {}
                }
            }
        }
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("construct_tests.rs");
    std::fs::write(out, code).unwrap();
}
