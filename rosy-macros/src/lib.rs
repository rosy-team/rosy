//! Embed Rosy programs in Rust.
//!
#![doc = include_str!("docs.md")]

use proc_macro::TokenStream;
use proc_macro2::{Delimiter, Group, TokenStream as TokenStream2, TokenTree};
use rosy_compiler::api::{
    BindingRequest, TranspileErrors, TranspileOptions, binding_input_ident, source_section,
    transpile_bound,
};
use std::path::{Path, PathBuf};
use syn::parse::{Parse, ParseStream};
use syn::{Ident, LitStr, Token};

struct Args {
    opts: TranspileOptions,
    bindings: Vec<Bind>,
    text: LitStr,
}

/// One `in`, `out` or `inout` binding.
struct Bind {
    request: BindingRequest,
    /// The input expression's tokens (`in`, `inout`).
    value: Option<TokenStream2>,
    output: bool,
}

/// The tokens of an expression, up to the next top-level comma.
fn expr_tokens(input: ParseStream) -> syn::Result<TokenStream2> {
    input.step(|cursor| {
        let mut rest = *cursor;
        let mut out = TokenStream2::new();
        while let Some((tt, next)) = rest.token_tree() {
            if matches!(&tt, TokenTree::Punct(p) if p.as_char() == ',') {
                break;
            }
            out.extend(std::iter::once(tt));
            rest = next;
        }
        if out.is_empty() {
            return Err(cursor.error("expected an expression"));
        }
        Ok((out, rest))
    })
}

impl Parse for Args {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let mut opts = TranspileOptions::default();
        let mut bindings: Vec<Bind> = Vec::new();
        loop {
            let (input_kw, output) = if input.peek(Token![in]) {
                input.parse::<Token![in]>()?;
                (true, false)
            } else if input.peek(Ident) {
                let id: Ident = input.fork().parse()?;
                match id.to_string().as_str() {
                    "out" => (false, true),
                    "inout" => (true, true),
                    "dynamic" | "cosy" => {
                        input.parse::<Ident>()?;
                        if id == "dynamic" {
                            opts.dynamic_types = true;
                        } else {
                            opts.cosy_syntax = true;
                        }
                        input.parse::<Token![,]>()?;
                        continue;
                    }
                    other => {
                        return Err(syn::Error::new(
                            id.span(),
                            format!(
                                "unknown rosy! option `{other}` (expected `dynamic`, `cosy`, \
                                 `in`, `out` or `inout`)"
                            ),
                        ));
                    }
                }
            } else {
                break;
            };
            if !input_kw || output {
                input.parse::<Ident>()?; // `out` / `inout`
            }
            let name: Ident = input.parse()?;
            let name_str = name.to_string().trim_start_matches("r#").to_string();
            if bindings.iter().any(|b| b.request.name == name_str) {
                return Err(syn::Error::new(
                    name.span(),
                    format!("`{name_str}` is bound twice"),
                ));
            }
            let value = if input_kw {
                input.parse::<Token![=]>()?;
                Some(expr_tokens(input)?)
            } else {
                None
            };
            input.parse::<Token![,]>()?;
            bindings.push(Bind {
                request: BindingRequest {
                    name: name_str,
                    input: input_kw,
                },
                value,
                output,
            });
        }
        let text: LitStr = input.parse()?;
        if !input.is_empty() {
            return Err(input.error("expected the Rosy source as one string literal"));
        }
        Ok(Args {
            opts,
            bindings,
            text,
        })
    }
}

/// Run a Rosy program given as a string literal.
///
#[doc = include_str!("docs.md")]
#[proc_macro]
pub fn rosy(input: TokenStream) -> TokenStream {
    let args = syn::parse_macro_input!(input as Args);
    expand(
        &args.text.value(),
        &args.text.token().to_string(),
        None,
        args.opts,
        &args.bindings,
        args.text.span(),
    )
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
    // Named as rustc names files (relative to the build directory), so its
    // run-time error locations read like rustc's.
    let shown = PathBuf::from(display_path(&path));
    expand(
        source_section(&file),
        "",
        Some(&shown),
        args.opts,
        &args.bindings,
        span,
    )
}

/// Where a string literal's content starts in its Rust file: the file as
/// rustc shows it, and the 1-based line and column of the first character
/// after the opening quote. `token` is the literal as written (`"..."`,
/// `r#"..."#`).
struct LiteralOrigin {
    file: String,
    line: u32,
    col: u32,
}

fn literal_origin(span: proc_macro2::Span, token: &str) -> Option<LiteralOrigin> {
    let span = span.unwrap();
    let prefix = token.find('"')? + 1;
    Some(LiteralOrigin {
        file: span.file(),
        line: span.line() as u32,
        col: span.column() as u32 + prefix as u32,
    })
}

/// A path as rustc shows paths: relative to the directory the build runs
/// in (the workspace root under cargo) when it is inside it.
fn display_path(path: &Path) -> String {
    let cwd = std::env::current_dir().ok();
    cwd.as_deref()
        .and_then(|d| path.strip_prefix(d).ok())
        .unwrap_or(path)
        .display()
        .to_string()
}

/// `file:line:col` for a location in the Rosy source: in its own file, or
/// for source given as a string, in the Rust file holding the string.
fn place(file: Option<&Path>, line: usize, col: usize, literal: Option<&LiteralOrigin>) -> String {
    let file =
        file.filter(|f| *f != Path::new(rosy_compiler::compiler::options::INLINE_SOURCE_NAME));
    match (file, literal) {
        (Some(f), _) => format!("{}:{line}:{col}", display_path(f)),
        (None, Some(o)) if line <= 1 => {
            format!("{}:{}:{}", o.file, o.line, o.col as usize + col - 1)
        }
        (None, Some(o)) => format!("{}:{}:{col}", o.file, o.line as usize + line - 1),
        (None, None) => format!("line {line}, col {col}"),
    }
}

/// A failed transpile as compile errors at the macro: one per Rosy error,
/// each with its place in the source (see [`place`]).
fn transpile_error(
    err: &rosy_compiler::api::Error,
    literal: Option<&LiteralOrigin>,
    span: proc_macro2::Span,
) -> TokenStream {
    let one = |e: &rosy_compiler::api::Error| -> String {
        if let Some(r) = e
            .chain()
            .filter_map(|c| c.downcast_ref::<rosy_compiler::errors::RosyError>())
            .find(|r| r.location.is_some())
        {
            let loc = r.location.as_ref().expect("found with a location");
            return format!(
                "Rosy: {}\n  --> {}: {}",
                r.message,
                place(loc.file.as_deref(), loc.line, loc.col, literal),
                loc.snippet
            );
        }
        if let Some(p) = e
            .chain()
            .find_map(|c| c.downcast_ref::<pest::error::Error<rosy_compiler::ast::Rule>>())
        {
            let (line, col) = match p.line_col {
                pest::error::LineColLocation::Pos(lc)
                | pest::error::LineColLocation::Span(lc, _) => lc,
            };
            return format!(
                "Rosy: syntax error: {}\n  --> {}: {}",
                p.variant.message(),
                place(p.path().map(Path::new), line, col, literal),
                p.line().trim()
            );
        }
        format!("Rosy: {e:#}")
    };
    let messages: Vec<String> = match err.downcast_ref::<TranspileErrors>() {
        Some(t) => t.errors.iter().map(one).collect(),
        None => vec![one(err)],
    };
    let mut combined: Option<syn::Error> = None;
    for m in messages {
        let e = syn::Error::new(span, m);
        match &mut combined {
            Some(c) => c.combine(e),
            None => combined = Some(e),
        }
    }
    combined
        .expect("at least one error")
        .to_compile_error()
        .into()
}

/// How the generated code reaches rosy-lib: through `rosy-embed` (under
/// whatever name the calling crate gave it) when the caller depends on it,
/// otherwise rosy-lib itself. `Err` when the caller has neither.
fn runtime_path() -> Result<String, String> {
    use proc_macro_crate::{FoundCrate, crate_name};
    match crate_name("rosy-embed") {
        // rosy-embed's own tests and docs: its lib says `extern crate self
        // as rosy_embed`, and its integration tests see it by that name.
        Ok(FoundCrate::Itself) => return Ok("::rosy_embed::__lib".to_string()),
        Ok(FoundCrate::Name(name)) => return Ok(format!("::{name}::__lib")),
        Err(_) => {}
    }
    match crate_name("rosy-lib") {
        Ok(FoundCrate::Name(name)) => Ok(format!("::{name}")),
        Ok(FoundCrate::Itself) => Ok("crate".to_string()),
        Err(_) => {
            Err("Rosy: add `rosy-embed` to [dependencies] (rosy! needs its runtime)".to_string())
        }
    }
}

fn error(span: proc_macro2::Span, msg: &str) -> TokenStream {
    syn::Error::new(span, msg).to_compile_error().into()
}

fn expand(
    source: &str,
    source_text: &str,
    path: Option<&Path>,
    opts: TranspileOptions,
    bindings: &[Bind],
    span: proc_macro2::Span,
) -> TokenStream {
    let runtime = match runtime_path() {
        Ok(r) => r,
        Err(msg) => return error(span, &msg),
    };
    let requests: Vec<BindingRequest> = bindings.iter().map(|b| b.request.clone()).collect();
    // Where the source string's lines are in the Rust file (rosy!; for
    // include_rosy! locations name the .fox/.rosy file itself).
    let literal = if path.is_none() {
        literal_origin(span, &source_text)
    } else {
        None
    };
    let opts = TranspileOptions {
        source_locations: true,
        ..opts
    };
    let t = match transpile_bound(source, path, opts, &requests) {
        Ok(t) => t,
        Err(e) => return transpile_error(&e, literal.as_ref(), span),
    };
    if t.needs_real_mpi {
        return error(
            span,
            "Rosy: this program needs a real MPI build (particle store or EXTERN), which rosy! doesn't support",
        );
    }
    if !t.extern_sources.is_empty() {
        return error(span, "Rosy: EXTERN kernels aren't supported by rosy!");
    }

    let mpi = if t.needs_mpi_ctx {
        "let mut rosy_mpi_context_inner = RosyMPIContext::new()
            .context(\"Failed to initialize Rosy MPI context\")?;
        let rosy_mpi_context: &mut RosyMPIContext = &mut rosy_mpi_context_inner;"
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
    let outputs: Vec<&str> = bindings
        .iter()
        .zip(&t.bindings)
        .filter(|(b, _)| b.output)
        .map(|(_, found)| found.rust_ident.as_str())
        .collect();
    let (value, finish) = match outputs.as_slice() {
        [] => (
            "()".to_string(),
            "Ok((out, _)) => out,".to_string(),
        ),
        outs => (
            if let [one] = outs { one.to_string() } else { format!("({})", outs.join(", ")) },
            "Ok((out, Some(value))) => { ::std::print!(\"{out}\"); value }
        Ok((out, None)) => panic!(\"Rosy program ended with QUIT 0 before its outputs could be read; output:\\n{out}\"),"
                .to_string(),
        ),
    };
    let code = format!(
        "#[allow(unused_imports)]
    use {runtime} as rosy_lib;
    #[allow(unused_variables, unused_assignments, unused_imports, unused_mut, unused_parens,
            dead_code, non_snake_case, unreachable_code, unused_braces, unused_must_use,
            clippy::all)]
    let __rosy_program = move || -> rosy_lib::__macro_support::anyhow::Result<_> {{
        use rosy_lib::*;
        use rosy_lib::__macro_support::anyhow::{{self, Context, Result, bail, ensure}};
        use rosy_lib::__macro_support::num_complex::{{self, Complex64}};
        fn rosy_elapsed_seconds() -> f64 {{ rosy_lib::output::elapsed_seconds() }}
        let start = ::std::time::Instant::now();
        {mpi}
        taylor::init_taylor(3, 6).context(\"Failed to initialize Taylor system\")?;
        {body}
        Ok({value})
    }};
    {track}
    match rosy_lib::output::run_captured_with({dir}, __rosy_program) {{
        {finish}
        Err(e) => match e.location {{
            Some(loc) => panic!(\"Rosy program failed at {{}}: {{e}}\", loc.render({literal_rt})),
            None => panic!(\"Rosy program failed: {{e}}\"),
        }},
    }}",
        body = t.body,
        literal_rt = match &literal {
            Some(o) => format!("Some(({:?}, {}u32, {}u32))", o.file, o.line, o.col),
            None => "None".to_string(),
        },
    );
    let rest: TokenStream2 = match code.parse() {
        Ok(ts) => ts,
        Err(e) => return error(span, &format!("Rosy: generated code doesn't tokenize: {e}")),
    };
    // Input expressions are evaluated first, in the caller's scope, with
    // their own spans (so a type error points at the expression).
    let mut block = TokenStream2::new();
    for (index, bind) in bindings.iter().enumerate() {
        if let Some(value) = &bind.value {
            let head: TokenStream2 = format!("let {} = ", binding_input_ident(index))
                .parse()
                .expect("let tokenizes");
            block.extend(head);
            block.extend(std::iter::once(TokenTree::Group(Group::new(
                Delimiter::Parenthesis,
                value.clone(),
            ))));
            block.extend(";".parse::<TokenStream2>().expect("; tokenizes"));
        }
    }
    block.extend(rest);
    TokenStream2::from(TokenTree::Group(Group::new(Delimiter::Brace, block))).into()
}
