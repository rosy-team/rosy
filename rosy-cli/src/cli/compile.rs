use anyhow::{Context, Result, anyhow, ensure};
use rosy_compiler::{ast, embedded, program::Program, resolve, transpile::*};
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};

use super::{BOLD, CYAN, DIM, GREEN, RED, RESET, YELLOW};

pub(crate) fn step(num: usize, total: usize, label: &str) {
    eprint!("{BOLD}{CYAN}[{num}/{total}]{RESET} {label}...");
}
pub(crate) fn step_done(start: Instant) {
    let ms = start.elapsed().as_millis();
    eprintln!(" {GREEN}done{RESET} {DIM}({ms}ms){RESET}");
}
pub(crate) fn step_fail() {
    eprintln!(" {RED}failed{RESET}");
}

pub(crate) fn rosy(
    script_path: &PathBuf,
    output_dir: Option<PathBuf>,
    release: bool,
    optimized: bool,
    trace_types: bool,
) -> Result<PathBuf> {
    let filename = script_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "unknown".into());
    let profile_label = if optimized {
        "optimized"
    } else if release {
        "release"
    } else {
        "debug"
    };
    eprintln!("{BOLD}        Rosy{RESET} v{}", env!("CARGO_PKG_VERSION"));
    eprintln!("{BOLD}  Transpiling{RESET} {filename} ({profile_label})");

    step(1, 6, "Reading");
    let t = Instant::now();
    let raw_script = std::fs::read_to_string(script_path).with_context(|| {
        format!(
            "Failed to read script file from `{}`!",
            super::display_path(script_path)
        )
    })?;
    step_done(t);

    compile_source(
        &raw_script,
        Some(script_path.as_path()),
        output_dir.unwrap_or_else(|| PathBuf::from(".rosy_output")),
        release,
        optimized,
        false,
        trace_types,
    )
}

pub(crate) fn compile_source(
    raw_script: &str,
    script_path: Option<&Path>,
    rosy_output_path: PathBuf,
    release: bool,
    optimized: bool,
    quiet: bool,
    trace_types: bool,
) -> Result<PathBuf> {
    let total_start = Instant::now();

    if !quiet {
        step(2, 6, "Parsing");
    }
    let t = Instant::now();
    rosy_compiler::syntax_config::apply_from_path(script_path);
    let program = ast::parse_source(raw_script)
        .context("Couldn't parse!")?
        .next()
        .context("Expected a program")?;
    if !quiet {
        step_done(t);
        step(3, 6, "Building AST");
    }

    let t = Instant::now();
    let mut ast = Program::from_rule_with_includes(
        program,
        script_path,
        &mut rosy_compiler::program::IncludeTracker::default(),
    )
    .context("Failed to build AST!")?
    .context("Expected a program")?;
    if !quiet {
        step_done(t);
        step(4, 6, "Resolving types");
    }

    let t = Instant::now();
    let (resolver, warnings) =
        resolve::TypeResolver::resolve(&mut ast).context("Failed to resolve types!")?;
    if !quiet {
        step_done(t);
        for w in &warnings {
            eprintln!("{BOLD}{YELLOW}    warning{RESET}: {}", w.message);
        }
        if trace_types {
            resolver.dump_resolution();
        }
        step(5, 6, "Generating Rust code");
    } else if trace_types {
        resolver.dump_resolution();
    }

    let t = Instant::now();
    let TranspilationOutput { serialization, .. } = ast
        .transpile(&mut TranspilationInputContext::default())
        .map_err(|vec_errs| {
            if !quiet {
                step_fail();
            }
            let mut combined = String::new();
            for (outer_ind, err) in vec_errs.iter().enumerate() {
                let mut body = String::new();
                for (ind, ctx) in err.chain().enumerate() {
                    body.push_str(&format!("  {}. {}\n", ind + 1, ctx));
                }
                combined.push_str(&format!(
                    "\n#{}: {}\nContext:\n{}",
                    outer_ind + 1,
                    err.root_cause(),
                    body
                ));
            }
            anyhow!(
                "Failed to transpile with the following errors:\n{}",
                combined
            )
        })?;

    // A COSY procedure Rosy does not know compiles to nothing. Say so: a
    // silent PROOT was why PHAD reused its first positions every step.
    if !quiet {
        let marker = "/* unimplemented COSY proc ";
        let mut missing = std::collections::BTreeMap::<&str, usize>::new();
        for piece in serialization.split(marker).skip(1) {
            if let Some(name) = piece.split(" */").next() {
                *missing.entry(name).or_default() += 1;
            }
        }
        for (name, uses) in &missing {
            eprintln!(
                "{BOLD}{YELLOW}    warning{RESET}: COSY procedure {name} is not implemented; {uses} call(s) do nothing"
            );
        }
    }

    // Context is injected whenever PNPRO/PLOOP mention it. The `mpi` crate
    // (and libffi) is only enabled for real parallel ops — serial PNPRO uses
    // the size=1 stub in rosy-lib.
    let needs_mpi_ctx = serialization.contains("rosy_mpi_context");
    let uses_mpi =
        serialization.contains("ploop_enter(")
            || serialization.contains(".coordinate(")
            || serialization.contains(".ps_call(")
            || serialization.contains("rosy_lib::extern_call(")
            || serialization.contains("rosy_lib::extern_call_rust(");

    // Files named by EXTERN statements, relative to the script: C files are
    // compiled by a build script, Rust files mounted as modules of main.rs.
    let mut kernels = Vec::<std::path::PathBuf>::new();
    let mut rust_kernels = Vec::<(String, std::path::PathBuf)>::new();
    for piece in serialization.split("/* rosy-extern-source \"").skip(1) {
        let Some(name) = piece.split("\" */").next() else { continue };
        let base = script_path.and_then(|p| p.parent()).unwrap_or(Path::new("."));
        let path = base.join(name);
        let path = path
            .canonicalize()
            .with_context(|| format!("EXTERN source {} not found", path.display()))?;
        match embedded::extern_module_name(name) {
            Some(module) => {
                if let Some((_, other)) = rust_kernels.iter().find(|(m, _)| *m == module) {
                    ensure!(
                        *other == path,
                        "EXTERN files {} and {} map to the same module name {module}; rename one",
                        other.display(),
                        path.display()
                    );
                } else {
                    rust_kernels.push((module, path));
                }
            }
            None => {
                if !kernels.contains(&path) {
                    kernels.push(path);
                }
            }
        }
    }

    let local_lib = embedded::create_output_project(&rosy_output_path, uses_mpi, optimized, &kernels)
        .context("Failed to create output project structure")?;
    if let Some(ref local) = local_lib {
        if !quiet {
            eprintln!(
                "{BOLD}{YELLOW}    warning{RESET}: using local rosy-lib ({})",
                super::display_path(local)
            );
        }
    }

    let mut new_contents = embedded::inject_code(&serialization, needs_mpi_ctx)
        .context("Failed to inject transpiled code into template")?;
    // Rust kernels: each file becomes a module of the program.
    for (module, path) in &rust_kernels {
        let path = path.to_string_lossy().replace('\\', "/");
        new_contents.push_str(&format!("\n#[path = {path:?}]\nmod {module};\n"));
    }

    embedded::write_project_source(
        &rosy_output_path,
        rosy_output_path.join("src").join("main.rs"),
        &new_contents,
    )
    .context("Failed to write Rust output file!")?;
    if !quiet {
        step_done(t);
        eprintln!("{BOLD}{CYAN}[6/6]{RESET} Compiling generated Rust code...");
    }

    let mut cargo_args = vec!["build", "--bin", "rosy-output"];
    if !quiet {
        cargo_args.push("--color");
        cargo_args.push("always");
    }
    if release {
        cargo_args.push("--release");
    }

    let mut cmd = Command::new("cargo");
    cmd.args(&cargo_args)
        .current_dir(&rosy_output_path)
        .stdin(std::process::Stdio::null());
    if quiet {
        cmd.stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
    }
    let status = if quiet {
        let output = cmd
            .output()
            .context("Failed to spawn cargo build process")?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!("generated code failed to compile\n{stderr}");
        }
        output.status
    } else {
        cmd.status()
            .context("Failed to spawn cargo build process")?
    };
    if !status.success() {
        eprintln!();
        eprintln!("{BOLD}{RED}  error:{RESET} The generated Rust code failed to compile.");
        eprintln!();
        eprintln!("  This is a bug in the Rosy transpiler, not in your code.");
        eprintln!("  Please report it at: {BOLD}https://github.com/rosy-team/rosy/issues{RESET}");
        eprintln!("  Include your {BOLD}source{RESET} files and the error output above.");
        anyhow::bail!(
            "Internal transpiler error: generated code failed to compile (exit code {:?})",
            status.code()
        );
    }

    let build_profile = if release { "release" } else { "debug" };
    let binary_name = if cfg!(windows) {
        "rosy-output.exe"
    } else {
        "rosy-output"
    };
    let binary_path = rosy_output_path
        .join("target")
        .join(build_profile)
        .join(binary_name);

    if !quiet {
        let total_ms = total_start.elapsed().as_millis();
        eprintln!(
            "{BOLD}{GREEN}    Finished{RESET} in {DIM}{:.2}s{RESET}",
            total_ms as f64 / 1000.0
        );
    }

    Ok(binary_path)
}

#[cfg(test)]
mod tests {
    //! The parts of a build that come before cargo (the end-to-end rebuild
    //! check, which runs cargo, is rosy-cli/tests/rebuild_same_dir.rs).
    use super::*;

    fn build(source: &str) -> Result<PathBuf> {
        let dir = tempfile::tempdir().unwrap();
        compile_source(source, None, dir.path().join("out"), false, false, true, false)
    }

    #[test]
    fn a_program_that_does_not_parse_is_an_error() {
        let err = build("BEGIN;\n VARIABLE (RE) X\nEND;\n").unwrap_err();
        assert!(format!("{err:#}").contains("Couldn't parse"), "{err:#}");
    }

    #[test]
    fn a_program_that_does_not_transpile_is_an_error() {
        let err = build("BEGIN;\n WRITE 6 NOSUCH;\nEND;\n").unwrap_err();
        let text = format!("{err:#}");
        assert!(text.contains("Failed to transpile"), "{text}");
        assert!(text.contains("NOSUCH"), "{text}");
    }
}
