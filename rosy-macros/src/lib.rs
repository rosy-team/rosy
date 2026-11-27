//! Embed Rosy programs in Rust.
//!
//! ```ignore
//! let out: String = rosy_macros::rosy!(r#"
//!     BEGIN;
//!         VARIABLE (RE) X;
//!         X := 2;
//!         WRITE 6 X*3;
//!     END;
//! "#);
//! assert_eq!(out.trim(), "6.000000000000000");
//!
//! let out = rosy_macros::include_rosy!("tests/prog.fox");
//! ```
//!
//! The program is transpiled when the calling crate compiles (a Rosy error is
//! a compile error), runs in-process when the expression is evaluated, and the
//! expression's value is everything the program wrote to unit 6. A runtime
//! error, a panic or `QUIT n` with n ≠ 0 panics with the program's message and
//! partial output; `QUIT 0` ends the program normally.
//!
//! Options go before the source, separated by commas:
//! - `cosy`: read the source as COSY syntax (`include_rosy!` also does this
//!   for `.fox` files);
//! - `dynamic`: type every variable `ANY`, the dynamic path (an oracle for
//!   type inference: the output must equal the typed build's).
//!
//! `include_rosy!` takes a path relative to the calling crate's
//! `CARGO_MANIFEST_DIR`. Only the part before the first line starting with
//! `======= ` is the program, so construct-case files work unchanged. The
//! program runs with the file's folder as working directory.
//!
//! The calling crate needs `rosy-lib` as a dependency. Runs are serialized
//! process-wide (`rosy_lib::output::run_captured`), because the runtime has
//! global state. Programs that need a real MPI build (PLOOP, the particle
//! store) or EXTERN kernels are refused at compile time.

use proc_macro::TokenStream;
use rosy_compiler::api::{TranspileOptions, source_section, transpile_source};
use std::path::{Path, PathBuf};
use syn::parse::{Parse, ParseStream};
use syn::{Ident, LitStr, Token};

struct Args {
    opts: TranspileOptions,
    text: LitStr,
}

impl Parse for Args {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let mut opts = TranspileOptions::default();
        while input.peek(Ident) {
            let id: Ident = input.parse()?;
            match id.to_string().as_str() {
                "dynamic" => opts.dynamic_types = true,
                "cosy" => opts.cosy_syntax = true,
                other => {
                    return Err(syn::Error::new(
                        id.span(),
                        format!("unknown rosy! option `{other}` (expected `dynamic` or `cosy`)"),
                    ));
                }
            }
            input.parse::<Token![,]>()?;
        }
        let text: LitStr = input.parse()?;
        if !input.is_empty() {
            return Err(input.error("expected the Rosy source as one string literal"));
        }
        Ok(Args { opts, text })
    }
}

/// Transpile a Rosy program given as a string literal; evaluates to its
/// unit-6 output (`String`). See the crate docs.
#[proc_macro]
pub fn rosy(input: TokenStream) -> TokenStream {
    let args = syn::parse_macro_input!(input as Args);
    expand(&args.text.value(), None, args.opts, args.text.span())
}

/// Like [`rosy!`], with the program read from a file (relative to the calling
/// crate's `CARGO_MANIFEST_DIR`).
#[proc_macro]
pub fn include_rosy(input: TokenStream) -> TokenStream {
    let args = syn::parse_macro_input!(input as Args);
    let span = args.text.span();
    let base = std::env::var("CARGO_MANIFEST_DIR")
        .map(PathBuf::from)
        .unwrap_or_default();
    let path = base.join(args.text.value());
    let file = match std::fs::read_to_string(&path) {
        Ok(f) => f,
        Err(e) => return error(span, &format!("cannot read {}: {e}", path.display())),
    };
    expand(source_section(&file), Some(&path), args.opts, span)
}

fn error(span: proc_macro2::Span, msg: &str) -> TokenStream {
    syn::Error::new(span, msg).to_compile_error().into()
}

fn expand(
    source: &str,
    path: Option<&Path>,
    opts: TranspileOptions,
    span: proc_macro2::Span,
) -> TokenStream {
    let t = match transpile_source(source, path, opts) {
        Ok(t) => t,
        Err(e) => return error(span, &format!("Rosy: {e:#}")),
    };
    if t.uses_mpi {
        return error(
            span,
            "Rosy: this program needs a real MPI build (PLOOP, particle store or EXTERN), which rosy! doesn't support",
        );
    }
    if !t.extern_sources.is_empty() {
        return error(span, "Rosy: EXTERN kernels aren't supported by rosy!");
    }

    let mpi = if t.needs_mpi_ctx {
        "let mut rosy_mpi_context_inner = RosyMPIContext::new()
            .context(\"Failed to initialize Rosy MPI context\")?;
        let rosy_mpi_context: &mut RosyMPIContext = &mut rosy_mpi_context_inner;
        let group_num = rosy_mpi_context.get_group_num(&mut &mut 1.0f64)
            .context(\"Failed to get group number\")? + 1.0f64;"
    } else {
        ""
    };
    let (track, dir) = match path {
        Some(p) => {
            let abs = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
            let dir = abs.parent().map(Path::to_path_buf).unwrap_or_default();
            (
                format!(
                    "const _: &[u8] = include_bytes!({:?});",
                    abs.to_string_lossy()
                ),
                format!("Some(::std::path::Path::new({:?}))", dir.to_string_lossy()),
            )
        }
        None => (String::new(), "None".to_string()),
    };
    let code = format!(
        "{{
    #[allow(unused_variables, unused_assignments, unused_imports, unused_mut, unused_parens,
            dead_code, non_snake_case, unreachable_code, unused_braces, unused_must_use,
            clippy::all)]
    fn __rosy_program() -> ::rosy_lib::__macro_support::anyhow::Result<()> {{
        use ::rosy_lib::*;
        use ::rosy_lib::__macro_support::anyhow::{{self, Context, Result, bail, ensure}};
        use ::rosy_lib::__macro_support::num_complex::{{self, Complex64}};
        fn rosy_elapsed_seconds() -> f64 {{ ::rosy_lib::output::elapsed_seconds() }}
        let start = ::std::time::Instant::now();
        {mpi}
        taylor::init_taylor(3, 6).context(\"Failed to initialize Taylor system\")?;
        {body}
        Ok(())
    }}
    {track}
    match ::rosy_lib::output::run_captured({dir}, __rosy_program) {{
        Ok(out) => out,
        Err(e) => panic!(\"Rosy program failed: {{e}}\"),
    }}
}}",
        body = t.body
    );
    match code.parse::<TokenStream>() {
        Ok(ts) => ts,
        Err(e) => error(span, &format!("Rosy: generated code doesn't tokenize: {e}")),
    }
}
