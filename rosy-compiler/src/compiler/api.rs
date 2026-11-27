//! One call from source text to the Rust body of a program, for tools that
//! embed Rosy (the `rosy!` macro) rather than build a binary.

use anyhow::{Context, Result, anyhow};
use std::path::Path;

use crate::{
    ast,
    program::{IncludeTracker, Program},
    resolve::TypeResolver,
    transpile::{TranspilationInputContext, TranspilationOutput, Transpile},
};

/// What [`transpile_source`] produces.
#[derive(Debug, Clone)]
pub struct Transpiled {
    /// Rust statements forming the body of the program's main function (what
    /// the CLI injects between `<INJECT_START>` and `<INJECT_END>`).
    pub body: String,
    /// The body refers to `rosy_mpi_context` (PNPRO, PROOT, PLOOP...).
    pub needs_mpi_ctx: bool,
    /// The CLI builds the program with rosy-lib's `mpi` feature (PLOOP, the
    /// particle store, EXTERN).
    pub uses_mpi: bool,
    /// The program can't run on the one-process stand-in (`mpi_serial`):
    /// the particle store or EXTERN. PLOOP, PNPRO and PROOT can, as COSY
    /// runs them on one process (`PLOOP I 1 1`).
    pub needs_real_mpi: bool,
    /// Files named by EXTERN statements, relative to the source.
    pub extern_sources: Vec<String>,
}

/// Options for [`transpile_source`].
#[derive(Debug, Clone, Copy, Default)]
pub struct TranspileOptions {
    /// Read the source as COSY syntax. Without a path, the default is Rosy
    /// syntax; with a path, a `.fox` extension also selects COSY syntax.
    pub cosy_syntax: bool,
    /// Type every slot `ANY` (see `options::set_dynamic_types`).
    pub dynamic_types: bool,
}

/// Parse, resolve and transpile `source`. `path`, when given, is where the
/// source lives (INCLUDE and EXTERN resolve relative to it).
pub fn transpile_source(
    source: &str,
    path: Option<&Path>,
    opts: TranspileOptions,
) -> Result<Transpiled> {
    // Parts of COSY handling key on the declaring file being `.fox`, not
    // only on the syntax flag, so COSY source without a file gets a
    // synthetic `.fox` path (relative: INCLUDE resolves from the current
    // directory).
    let synthetic = std::path::PathBuf::from("rosy-source.fox");
    let path = match path {
        None if opts.cosy_syntax => Some(synthetic.as_path()),
        other => other,
    };
    let was_dynamic = super::options::dynamic_types();
    super::options::set_dynamic_types(opts.dynamic_types);
    let result = crate::syntax_config::with_path(path, || {
        if opts.cosy_syntax {
            crate::syntax_config::set_cosy_syntax(true);
        }
        transpile_inner(source, path)
    });
    super::options::set_dynamic_types(was_dynamic);
    result
}

fn transpile_inner(source: &str, path: Option<&Path>) -> Result<Transpiled> {
    let program = ast::parse_source(source)
        .context("Couldn't parse!")?
        .next()
        .context("Expected a program")?;
    let mut ast = Program::from_rule_with_includes(program, path, &mut IncludeTracker::default())
        .context("Failed to build AST!")?
        .context("Expected a program")?;
    TypeResolver::resolve(&mut ast).context("Failed to resolve types!")?;
    let TranspilationOutput { serialization, .. } = ast
        .transpile(&mut TranspilationInputContext::default())
        .map_err(|errs| {
            let mut combined = String::new();
            for (i, err) in errs.iter().enumerate() {
                combined.push_str(&format!("\n#{}: {err:#}", i + 1));
            }
            anyhow!("Failed to transpile:{combined}")
        })?;

    let needs_mpi_ctx = serialization.contains("rosy_mpi_context");
    let uses_mpi = serialization.contains("ploop_enter(")
        || serialization.contains(".coordinate(")
        || serialization.contains(".ps_call(")
        || serialization.contains("rosy_lib::extern_call(")
        || serialization.contains("rosy_lib::extern_call_rust(");
    let needs_real_mpi = serialization.contains(".ps_call(")
        || serialization.contains("rosy_lib::extern_call(")
        || serialization.contains("rosy_lib::extern_call_rust(");
    let extern_sources = serialization
        .split("/* rosy-extern-source \"")
        .skip(1)
        .filter_map(|piece| piece.split("\" */").next())
        .map(str::to_string)
        .collect();

    Ok(Transpiled {
        body: serialization,
        needs_mpi_ctx,
        uses_mpi,
        needs_real_mpi,
        extern_sources,
    })
}

/// The source part of a construct-case file: everything before the first
/// line starting with `======= ` (`expect`, `fox`, ...).
pub fn source_section(file: &str) -> &str {
    let mut end = 0;
    for line in file.split_inclusive('\n') {
        if line.starts_with("======= ") {
            return &file[..end];
        }
        end += line.len();
    }
    file
}

/// The `======= expect` section of a construct-case file, if any.
pub fn expect_section(file: &str) -> Option<String> {
    let mut out: Option<String> = None;
    for line in file.lines() {
        if let Some(name) = line.strip_prefix("======= ") {
            if out.is_some() {
                break;
            }
            if name.trim() == "expect" {
                out = Some(String::new());
            }
            continue;
        }
        if let Some(buf) = out.as_mut() {
            buf.push_str(line);
            buf.push('\n');
        }
    }
    out
}

/// The comparison `rosy test` uses: trailing blanks of each line and blank
/// lines at either end are ignored.
pub fn normalize_output(s: &str) -> String {
    s.lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections() {
        let f = "BEGIN;\nEND;\n\n======= expect\n 1\n\n======= fox\nX\n";
        assert_eq!(source_section(f), "BEGIN;\nEND;\n\n");
        assert_eq!(expect_section(f).as_deref(), Some(" 1\n\n"));
        assert_eq!(normalize_output(" 1  \n\n"), "1");
    }

    #[test]
    fn transpiles_a_program() {
        let t = transpile_source(
            "BEGIN;\n VARIABLE (RE) X;\n X := 2;\n WRITE 6 X;\nEND;\n",
            None,
            TranspileOptions::default(),
        )
        .unwrap();
        assert!(t.body.contains("rosy_println!"));
        assert!(!t.uses_mpi);
        assert!(!t.needs_real_mpi);
    }

    fn flags(body: &str) -> (bool, bool) {
        let src = format!("BEGIN;\n VARIABLE (RE) A;\n VARIABLE (RE) B;\n{body}END;\n");
        let t = transpile_source(&src, None, TranspileOptions::default())
            .unwrap_or_else(|e| panic!("{body}: {e:#}"));
        (t.uses_mpi, t.needs_real_mpi)
    }

    /// Each kind of real-MPI statement on its own needs a real MPI build;
    /// PLOOP alone and a plain program don't (rosy-team/rosy#123 finding 43
    /// review).
    #[test]
    fn which_programs_need_a_real_mpi_build() {
        assert_eq!(
            flags(" PSPUT A A A A A A A;\n"),
            (true, true),
            "particle store"
        );
        assert_eq!(
            flags(" EXTERN 'kernel.c' 'f' A B;\n"),
            (true, true),
            "C kernel"
        );
        assert_eq!(
            flags(" EXTERN 'kernel.rs' 'f' A B;\n"),
            (true, true),
            "Rust kernel"
        );
        assert_eq!(
            flags(" VARIABLE (RE 1) X;\n PLOOP A 1 1;\n X(A) := A;\n ENDPLOOP X;\n"),
            (true, false),
            "PLOOP"
        );
        assert_eq!(flags(" A := 1;\n WRITE 6 A;\n"), (false, false), "plain");
    }

    /// PLOOP builds with the `mpi` feature in the CLI, but runs on the
    /// one-process stand-in, so rosy! takes it.
    #[test]
    fn ploop_uses_mpi_but_runs_on_one_process() {
        let t = transpile_source(
            "BEGIN;\n VARIABLE (RE) I;\n VARIABLE (RE 2) X;\n PLOOP I 1 1;\n X(I) := I;\n ENDPLOOP X;\nEND;\n",
            None,
            TranspileOptions::default(),
        )
        .unwrap();
        assert!(t.uses_mpi);
        assert!(t.needs_mpi_ctx);
        assert!(!t.needs_real_mpi);
    }
}
