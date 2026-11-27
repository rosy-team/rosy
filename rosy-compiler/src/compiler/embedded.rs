//! # Embedded Runtime Scaffolding
//!
//! Writes project scaffolding (Cargo.toml, main.rs template) into the
//! generated output directory. `rosy-lib` comes from the local checkout
//! when present, otherwise crates.io.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// The module a Rust kernel file (`EXTERN 'file.rs' ...`) is mounted as in
/// the generated program, derived from the path as written in the script;
/// `None` for a C file. The statement and the CLI both use this, so the
/// call and the `mod` line always agree.
pub fn extern_module_name(file: &str) -> Option<String> {
    if !file.ends_with(".rs") {
        return None;
    }
    let stem: String = file
        .trim_end_matches(".rs")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' })
        .collect();
    Some(format!("rosy_extern_{stem}"))
}

fn write_if_changed(path: impl AsRef<Path>, contents: impl AsRef<[u8]>) -> std::io::Result<()> {
    let path = path.as_ref();
    let contents = contents.as_ref();
    if path
        .exists()
        .then(|| std::fs::read(path).ok())
        .flatten()
        .as_deref()
        == Some(contents)
    {
        return Ok(());
    }
    std::fs::write(path, contents)
}

/// Writes a source file of the generated project (`src/main.rs`,
/// `build.rs`) when its contents changed, and makes sure cargo sees the
/// change.
///
/// Cargo counts a source as unchanged when its mtime is not newer than the
/// start of the last build of the program (cargo's `invoked.timestamp`).
/// On a file system with 1-second timestamps (Lustre, HFS+, many network
/// mounts), a program written in the same second the previous build
/// started looked unchanged: cargo skipped the compile and the previous
/// program's binary came back (rosy-team/rosy#123 finding 44). A file that
/// is unchanged is left alone, so a rebuild of the same program stays free.
pub fn write_project_source(
    output_dir: &Path,
    path: impl AsRef<Path>,
    contents: impl AsRef<[u8]>,
) -> std::io::Result<()> {
    let path = path.as_ref();
    let contents = contents.as_ref();
    if std::fs::read(path).ok().as_deref() == Some(contents) {
        return Ok(());
    }
    std::fs::write(path, contents)?;
    ensure_after_last_build(output_dir, path)
}

/// Moves `path`'s mtime past every record cargo kept of the program's
/// previous builds, if it isn't already. Two seconds clear file systems
/// that store whole (or even) seconds.
fn ensure_after_last_build(output_dir: &Path, path: &Path) -> std::io::Result<()> {
    let Some(last) = last_build_time(output_dir) else {
        return Ok(());
    };
    if std::fs::metadata(path)?.modified()? <= last {
        let file = std::fs::File::options().write(true).open(path)?;
        file.set_modified(last + std::time::Duration::from_secs(2))?;
    }
    Ok(())
}

/// The newest mtime among cargo's records of the generated program's
/// builds, in every profile. Cargo keeps `invoked.timestamp` (the start of
/// the last build) and the dep-info files it compares sources against in
/// `target/<profile>/.fingerprint/rosy-output-<hash>/`, or, in the newer
/// build-dir layout, `target/<profile>/build/rosy-output/<hash>/fingerprint/`
/// (and `run/` for the build script).
fn last_build_time(output_dir: &Path) -> Option<std::time::SystemTime> {
    let mut record_dirs = Vec::new();
    for profile in std::fs::read_dir(output_dir.join("target")).ok()?.flatten() {
        let profile = profile.path();
        if let Ok(units) = std::fs::read_dir(profile.join(".fingerprint")) {
            for unit in units.flatten() {
                if unit.file_name().to_string_lossy().starts_with("rosy-output-") {
                    record_dirs.push(unit.path());
                }
            }
        }
        if let Ok(units) = std::fs::read_dir(profile.join("build").join("rosy-output")) {
            for unit in units.flatten() {
                record_dirs.push(unit.path().join("fingerprint"));
                record_dirs.push(unit.path().join("run"));
            }
        }
    }
    let mut newest = None;
    for dir in record_dirs {
        let Ok(files) = std::fs::read_dir(dir) else {
            continue;
        };
        for file in files.flatten() {
            if let Ok(t) = file.metadata().and_then(|m| m.modified()) {
                newest = newest.max(Some(t));
            }
        }
    }
    newest
}

/// Embedded main.rs template for generated projects
const MAIN_RS_TEMPLATE: &str = include_str!("../../assets/output_template/main.rs");

/// Strip Windows `\\?\` / `\\?\UNC\` prefixes from `canonicalize()` so the
/// path is usable in Cargo.toml and human-readable in diagnostics.
fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path
    }
}

fn local_rosy_lib() -> Option<PathBuf> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("rosy-lib");
    p.is_dir()
        .then(|| p.canonicalize().ok())
        .flatten()
        .map(strip_verbatim_prefix)
}

/// Generates a Cargo.toml for the output project
fn generate_cargo_toml(optimized: bool, rosy_lib_dep: &str, kernels: bool) -> String {
    let build_deps = if kernels { "\n[build-dependencies]\ncc = \"1\"\n" } else { "" };
    let profile_section = if optimized {
        "\n[profile.release]\nopt-level = 3\nlto = \"fat\"\ncodegen-units = 1\npanic = \"abort\"\n"
    } else {
        // codegen-units = 1 is essential: DA hot paths span taylor/ and intrinsics/ modules,
        // and cross-unit inlining requires LTO or single codegen unit.
        "\n[profile.release]\ncodegen-units = 1\n"
    };

    format!(
        "[workspace]\n\n[package]\nname = \"rosy-output\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\nanyhow = \"1.0\"\n{rosy_lib_dep}\nnum-complex = \"0.4\"\n{build_deps}{profile_section}"
    )
}

/// Creates the output project structure in the specified directory.
///
/// Returns `Some(local rosy-lib path)` when the workspace checkout is used
/// instead of the vendored copy.
pub fn create_output_project(
    output_dir: &Path,
    uses_mpi: bool,
    optimized: bool,
    kernels: &[PathBuf],
) -> Result<Option<PathBuf>> {
    // Create the directory structure
    std::fs::create_dir_all(output_dir.join("src"))
        .context("Failed to create output directory structure")?;

    let mut features = Vec::new();
    if uses_mpi {
        features.push("\"mpi\"");
    }
    if optimized {
        features.push("\"nightly-simd\"");
    }
    let features_toml = if features.is_empty() {
        String::new()
    } else {
        format!(", features = [{}]", features.join(", "))
    };

    let local = local_rosy_lib();
    let rosy_lib_dep = if let Some(ref local) = local {
        let path = local.to_string_lossy().replace('\\', "/");
        format!("rosy-lib = {{ path = \"{path}\"{features_toml} }}")
    } else {
        format!(
            "rosy-lib = {{ version = \"{}\"{features_toml} }}",
            env!("CARGO_PKG_VERSION")
        )
    };

    // Write Cargo.toml
    write_if_changed(
        output_dir.join("Cargo.toml"),
        generate_cargo_toml(optimized, &rosy_lib_dep, !kernels.is_empty()),
    )
    .context("Failed to write Cargo.toml template")?;

    // C files the program supplies (`EXTERN`) are compiled by a build script.
    // ROSY_EXTERN_CFLAGS and ROSY_EXTERN_LIBS (or the older ROSY_KERNEL_*
    // names), read when the program is
    // built, add compiler flags and libraries to link.
    let build_rs = output_dir.join("build.rs");
    if kernels.is_empty() {
        if build_rs.exists() {
            std::fs::remove_file(&build_rs).context("Failed to remove a stale build.rs")?;
        }
    } else {
        let mut script = String::from("fn main() {\n    let mut build = cc::Build::new();\n    build.opt_level(3);\n");
        for kernel in kernels {
            let path = kernel.to_string_lossy().replace('\\', "/");
            script.push_str(&format!("    build.file({path:?});\n    println!(\"cargo:rerun-if-changed={{}}\", {path:?});\n"));
            // Headers beside the kernel may change too.
            if let Some(dir) = kernel.parent() {
                let dir = dir.to_string_lossy().replace('\\', "/");
                script.push_str(&format!("    println!(\"cargo:rerun-if-changed={{}}\", {dir:?});\n"));
            }
        }
        script.push_str(concat!(
            "    println!(\"cargo:rerun-if-env-changed=ROSY_EXTERN_CFLAGS\");\n",
            "    println!(\"cargo:rerun-if-env-changed=ROSY_EXTERN_LIBS\");\n",
            "    println!(\"cargo:rerun-if-env-changed=ROSY_KERNEL_CFLAGS\");\n",
            "    println!(\"cargo:rerun-if-env-changed=ROSY_KERNEL_LIBS\");\n",
            "    let env = |new: &str, old: &str| std::env::var(new).or_else(|_| std::env::var(old)).unwrap_or_default();\n",
            "    for flag in env(\"ROSY_EXTERN_CFLAGS\", \"ROSY_KERNEL_CFLAGS\").split_whitespace() {\n        build.flag(flag);\n    }\n",
            "    build.compile(\"rosy_externs\");\n",
            "    for lib in env(\"ROSY_EXTERN_LIBS\", \"ROSY_KERNEL_LIBS\").split_whitespace() {\n        println!(\"cargo:rustc-link-lib={lib}\");\n    }\n",
            "}\n",
        ));
        write_project_source(output_dir, &build_rs, script).context("Failed to write build.rs")?;
    }

    // A placeholder main.rs for a new project. An existing one is left for
    // the caller to replace with `write_project_source`, which needs the
    // previous program to tell whether it changed.
    let main_rs = output_dir.join("src").join("main.rs");
    if !main_rs.exists() {
        std::fs::write(&main_rs, MAIN_RS_TEMPLATE).context("Failed to write main.rs template")?;
    }

    Ok(local)
}

/// Injects the transpiled code into the main.rs template.
///
/// When `uses_mpi` is false, the MPI initialization block (between
/// `// <MPI_START>` and `// <MPI_END>`) is stripped from the output.
pub fn inject_code(transpiled_code: &str, uses_mpi: bool) -> Result<String> {
    let mut template = MAIN_RS_TEMPLATE.to_string();

    // Strip MPI initialization block when not needed
    if !uses_mpi {
        let mpi_parts: Vec<&str> = template.split("// <MPI_START>").collect();
        anyhow::ensure!(
            mpi_parts.len() == 2,
            "Expected exactly one '// <MPI_START>' in main.rs template!"
        );
        let before_mpi = mpi_parts[0];
        let after_mpi_parts: Vec<&str> = mpi_parts[1].split("// <MPI_END>").collect();
        anyhow::ensure!(
            after_mpi_parts.len() == 2,
            "Expected exactly one '// <MPI_END>' in main.rs template!"
        );
        let after_mpi = after_mpi_parts[1];
        template = format!("{}{}", before_mpi, after_mpi);
    }

    // Split by injection markers
    let parts: Vec<&str> = template.split("// <INJECT_START>").collect();
    anyhow::ensure!(
        parts.len() == 2,
        "Expected exactly one '// <INJECT_START>' in main.rs template!"
    );

    let before_inject = parts[0];
    let parts: Vec<&str> = parts[1].split("// <INJECT_END>").collect();
    anyhow::ensure!(
        parts.len() == 2,
        "Expected exactly one '// <INJECT_END>' in main.rs template!"
    );

    let after_inject = parts[1];

    // Format the transpiled code with proper indentation
    let indented_code = transpiled_code
        .lines()
        .map(|line| format!("\t{}", line))
        .collect::<Vec<String>>()
        .join("\n");

    Ok(format!(
        "{}// <INJECT_START>\n{}\n\t// <INJECT_END>{}",
        before_inject, indented_code, after_inject
    ))
}

#[cfg(test)]
mod tests {
    //! rosy-team/rosy#123 finding 44: cargo skips a source whose mtime is
    //! not newer than its records of the last build, so a program written
    //! in the same second as the previous build (1-second timestamps)
    //! produced the previous binary. These tests set the mtimes by hand, as
    //! a 1-second file system would leave them.
    use super::*;
    use std::time::{Duration, SystemTime};

    fn set_mtime(path: &Path, t: SystemTime) {
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(t)
            .unwrap();
    }

    fn mtime(path: &Path) -> SystemTime {
        std::fs::metadata(path).unwrap().modified().unwrap()
    }

    /// A project folder with `src/main.rs` holding `old`, and cargo's
    /// records of a previous build in `profile`, all stamped `built`.
    fn project(old: &str, profile: &str, built: SystemTime) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        let main_rs = dir.path().join("src").join("main.rs");
        std::fs::write(&main_rs, old).unwrap();
        let unit = dir.path().join("target").join(profile).join(".fingerprint").join("rosy-output-0123abcd");
        std::fs::create_dir_all(&unit).unwrap();
        for name in ["invoked.timestamp", "dep-bin-rosy-output", "bin-rosy-output"] {
            std::fs::write(unit.join(name), "").unwrap();
            set_mtime(&unit.join(name), built);
        }
        // Another package's records don't count.
        let other = dir.path().join("target").join(profile).join(".fingerprint").join("rosy-lib-0123abcd");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("invoked.timestamp"), "").unwrap();
        set_mtime(&other.join("invoked.timestamp"), built + Duration::from_secs(3600));
        (dir, main_rs)
    }

    /// A whole second, as Lustre or HFS+ store it.
    fn whole_second(offset: i64) -> SystemTime {
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs();
        SystemTime::UNIX_EPOCH + Duration::from_secs((now as i64 + offset) as u64)
    }

    #[test]
    fn new_program_written_in_the_second_of_the_last_build_is_newer() {
        // The verifier's reproduction: main.rs ends up with exactly the
        // dep-info file's mtime (`touch -r`).
        let built = whole_second(0);
        let (dir, main_rs) = project("fn main() { A }", "release", built);
        set_mtime(&main_rs, built);
        ensure_after_last_build(dir.path(), &main_rs).unwrap();
        assert!(mtime(&main_rs) > built, "equal mtime must be moved past the build");
        assert_eq!(mtime(&main_rs), built + Duration::from_secs(2));
    }

    #[test]
    fn a_source_older_than_the_last_build_is_moved_past_it() {
        let built = whole_second(30);
        let (dir, main_rs) = project("fn main() { A }", "debug", built);
        write_project_source(dir.path(), &main_rs, "fn main() { B }").unwrap();
        assert_eq!(std::fs::read_to_string(&main_rs).unwrap(), "fn main() { B }");
        assert_eq!(mtime(&main_rs), built + Duration::from_secs(2));
    }

    #[test]
    fn a_source_newer_than_the_last_build_keeps_its_mtime() {
        // Control: the common case on a nanosecond file system.
        let built = whole_second(-30);
        let (dir, main_rs) = project("fn main() { A }", "release", built);
        let before = SystemTime::now() - Duration::from_secs(1);
        write_project_source(dir.path(), &main_rs, "fn main() { B }").unwrap();
        let t = mtime(&main_rs);
        assert!(t >= before && t <= SystemTime::now() + Duration::from_secs(1), "{t:?}");
        // One nanosecond-ish past the build is enough: no bump.
        set_mtime(&main_rs, built + Duration::from_secs(1));
        ensure_after_last_build(dir.path(), &main_rs).unwrap();
        assert_eq!(mtime(&main_rs), built + Duration::from_secs(1));
    }

    #[test]
    fn records_in_the_new_build_dir_layout_count() {
        // Newer cargo: target/<profile>/build/<package>/<hash>/fingerprint/.
        let built = whole_second(20);
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        let main_rs = dir.path().join("src").join("main.rs");
        std::fs::write(&main_rs, "A").unwrap();
        let unit = dir.path().join("target/debug/build/rosy-output/61402a3cec1c108a/fingerprint");
        std::fs::create_dir_all(&unit).unwrap();
        for name in ["invoked.timestamp", "dep-bin-rosy-output"] {
            std::fs::write(unit.join(name), "").unwrap();
            set_mtime(&unit.join(name), built);
        }
        // Another package's records don't count.
        let other = dir.path().join("target/debug/build/rosy-lib/940f124b0495492a/fingerprint");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("invoked.timestamp"), "").unwrap();
        set_mtime(&other.join("invoked.timestamp"), built + Duration::from_secs(3600));
        set_mtime(&main_rs, built);
        ensure_after_last_build(dir.path(), &main_rs).unwrap();
        assert_eq!(mtime(&main_rs), built + Duration::from_secs(2));
        write_project_source(dir.path(), &main_rs, "B").unwrap();
        assert_eq!(mtime(&main_rs), built + Duration::from_secs(2));
    }

    #[test]
    fn the_newest_record_in_any_profile_counts() {
        let built = whole_second(10);
        let (dir, main_rs) = project("A", "debug", built);
        let unit = dir.path().join("target/release/.fingerprint/rosy-output-ffff");
        std::fs::create_dir_all(&unit).unwrap();
        std::fs::write(unit.join("invoked.timestamp"), "").unwrap();
        set_mtime(&unit.join("invoked.timestamp"), built + Duration::from_secs(5));
        set_mtime(&main_rs, built + Duration::from_secs(5));
        ensure_after_last_build(dir.path(), &main_rs).unwrap();
        assert_eq!(mtime(&main_rs), built + Duration::from_secs(7));
    }

    #[test]
    fn an_unchanged_source_is_left_alone() {
        let built = whole_second(30);
        let (dir, main_rs) = project("same", "release", built);
        let old = whole_second(-100);
        set_mtime(&main_rs, old);
        write_project_source(dir.path(), &main_rs, "same").unwrap();
        assert_eq!(mtime(&main_rs), old);
    }

    #[test]
    fn a_first_build_writes_without_records() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.rs");
        write_project_source(dir.path(), &path, "fn main() {}").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "fn main() {}");
        assert!(last_build_time(dir.path()).is_none());
    }

    #[test]
    fn create_output_project_keeps_the_previous_program() {
        // The comparison needs the previous program: the scaffolding must
        // not overwrite it with the template first.
        let dir = tempfile::tempdir().unwrap();
        create_output_project(dir.path(), false, false, &[]).unwrap();
        let main_rs = dir.path().join("src").join("main.rs");
        assert_eq!(std::fs::read_to_string(&main_rs).unwrap(), MAIN_RS_TEMPLATE);
        std::fs::write(&main_rs, "previous program").unwrap();
        create_output_project(dir.path(), false, false, &[]).unwrap();
        assert_eq!(std::fs::read_to_string(&main_rs).unwrap(), "previous program");
    }
}
