//! # Rosy Language Reference
//!
//! This is the complete reference for the Rosy programming language. A Rosy
//! program is a `BEGIN; ... END;` block containing [`statements`] that operate
//! on [`expressions`].
//!
//! ## Where to start
//!
//! - **Writing statements** (declarations, loops, I/O, etc.) → **[`statements`]**
//! - **Using expressions** (operators, functions, literals) → **[`expressions`]**
//!
//! Both modules have "Looking for something?" tables that link directly to
//! every language construct.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use crate::{
    ast::{FromRule, Rule},
    program::statements::Statement,
    transpile::*,
};

pub mod expressions;
pub mod manifest;
pub mod statements;
pub mod syntax_config;
use anyhow::{Context, Error, Result, bail};
use manifest::RosyToml;
/// Discriminator for the `MODULE` statement's source-type literal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModuleSourceType {
    /// `MODULE PATH "<dir>" [<version>];` — local directory.
    Path,
    /// `MODULE GITHUB "<owner>/<repo>" [<version>];` — git-cloned package.
    Github,
}

impl ModuleSourceType {
    fn label(self) -> &'static str {
        match self {
            ModuleSourceType::Path => "PATH",
            ModuleSourceType::Github => "GITHUB",
        }
    }
}

/// Parsed `MODULE` statement: source-type literal + path string + optional version pin.
#[derive(Debug)]
struct ModuleInfo {
    source_type: ModuleSourceType,
    path: String,
    version: Option<String>,
}

/// Tracks INCLUDE resolution across one compilation unit.
///
/// Two distinct concerns share this struct because they share lookup paths:
///
/// * `in_progress` — files currently being parsed up the recursion stack.
///   A repeated INCLUDE of an in-progress file is a true cycle (A→B→A) and
///   surfaces as a `Circular INCLUDE detected` error.
///
/// * `completed` — files that have been fully resolved at least once. A
///   repeated INCLUDE of a completed file is silently skipped (no-op),
///   which mirrors Rust's `mod foo;` and Python's `import foo` semantics:
///   declarations inside the included file enter the program exactly once,
///   even when several leaf files all `INCLUDE` the same library.
///
/// Without `completed`, a library file that shares a header (e.g.
/// `libcosy/helpers/math.rosy` declaring `INCLUDE '../globals.rosy';` so
/// it stands alone for LSP analysis) would re-emit every VARIABLE in
/// globals when transitively pulled through `INCLUDE 'libcosy';`.
#[derive(Debug, Default)]
pub struct IncludeTracker {
    in_progress: HashSet<PathBuf>,
    completed: HashSet<PathBuf>,
}

#[derive(Debug)]
pub struct Program {
    pub statements: Vec<Statement>,
    /// Top-level variables an embedding program reads or sets (`rosy!`'s
    /// `in`/`out`). Empty for an ordinary program.
    pub bindings: Vec<BindingRequest>,
    /// What the last transpile found for each of `bindings`, in order.
    pub found_bindings: std::cell::RefCell<Vec<Binding>>,
}

/// A top-level variable the embedding program asks to bind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindingRequest {
    /// The variable's name as the embedding program spells it (COSY syntax
    /// ignores case, as for any use of the name).
    pub name: String,
    /// The program starts with the value of the Rust expression bound to
    /// `__rosy_in_<index>` (`index` is the position in `bindings`), set
    /// right after the declaration.
    pub input: bool,
}

/// A top-level variable bound to the embedding program, as transpiled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    /// The name as requested.
    pub name: String,
    /// The Rust local holding it in the transpiled body.
    pub rust_ident: String,
    /// Its Rust type, e.g. `f64`, `Vec<f64>`, `RosyValue`.
    pub rust_type: String,
    /// Its Rosy type, e.g. `(RE)`, `(VE)`, `(RE 1D)`.
    pub rosy_type: String,
}

/// The Rust local a bound input's value arrives in.
pub fn binding_input_ident(index: usize) -> String {
    format!("__rosy_in_{index}")
}
impl TranspileableStatement for Program {}
impl FromRule for Program {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Program>> {
        Program::from_rule_with_includes(pair, None, &mut IncludeTracker::default())
    }
}

impl Program {
    /// Parse a program, recursively resolving INCLUDE statements at the AST level.
    ///
    /// Each included file must be a complete `BEGIN; ... END;` program.
    /// Its statements are spliced into the parent at the INCLUDE site.
    /// Repeated INCLUDEs of the same file (across different parents) are
    /// idempotent — declarations enter the program exactly once.
    pub fn from_rule_with_includes(
        pair: pest::iterators::Pair<Rule>,
        source_path: Option<&Path>,
        tracker: &mut IncludeTracker,
    ) -> Result<Option<Program>> {
        // A fresh tracker means a top-level program (INCLUDEs reuse theirs).
        if tracker.in_progress.is_empty() && tracker.completed.is_empty() {
            crate::syntax_config::reset_declared_names();
        }
        crate::syntax_config::with_path(source_path, || {
            Self::from_rule_with_includes_inner(pair, source_path, tracker)
        })
    }

    fn from_rule_with_includes_inner(
        pair: pest::iterators::Pair<Rule>,
        source_path: Option<&Path>,
        tracker: &mut IncludeTracker,
    ) -> Result<Option<Program>> {
        let mut statements = Vec::new();

        for stmt in pair.into_inner() {
            if stmt.as_rule() == Rule::include_stmt {
                // Extract the path from the string literal inside `include_stmt`
                let include_path = Self::extract_include_path(&stmt)?;

                // Resolve relative to the including file's directory
                let base_dir = source_path.and_then(|p| p.parent());
                let resolved = if Path::new(&include_path).is_absolute() {
                    PathBuf::from(&include_path)
                } else {
                    let base = base_dir.ok_or_else(|| {
                        anyhow::anyhow!(
                            "Cannot resolve relative INCLUDE '{}' — source file path is unknown \
                             (hint: save the file to disk first)",
                            include_path,
                        )
                    })?;
                    base.join(&include_path)
                };

                let canonical = Self::resolve_include_file(&resolved, &include_path)?;

                Self::splice_resolved_file(canonical, &mut statements, tracker)?;
            } else if stmt.as_rule() == Rule::module_stmt {
                Self::process_module_stmt(&stmt, source_path, &mut statements, tracker)?;
            } else {
                let pair_input = stmt.as_str();
                if let Some(statement) = Statement::from_rule(stmt)
                    .with_context(|| format!("Failed to build statement from:\n{}", pair_input))?
                {
                    statements.push(statement);
                }
            }
        }

        Ok(Some(Program {
            statements,
            bindings: Vec::new(),
            found_bindings: Default::default(),
        }))
    }

    fn is_include_source(path: &Path) -> bool {
        path.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("fox") || e.eq_ignore_ascii_case("rosy"))
    }

    /// Explicit `.fox`/`.rosy` is that file. No extension: collect unique hits
    /// among `name.fox`, `name.rosy`, `name/mod.fox`, `name/mod.rosy`.
    fn resolve_include_file(resolved: &Path, include_path: &str) -> Result<PathBuf> {
        if Self::is_include_source(resolved) {
            if resolved.is_file() {
                return std::fs::canonicalize(resolved).with_context(|| {
                    format!("Failed to canonicalize INCLUDE '{}'", resolved.display())
                });
            }
            bail!(
                "Failed to resolve INCLUDE path '{}' — file '{}' not found",
                include_path,
                resolved.display()
            );
        }

        let candidates = [
            resolved.with_extension("fox"),
            resolved.with_extension("rosy"),
            resolved.join("mod.fox"),
            resolved.join("mod.rosy"),
        ];
        let mut found = Vec::new();
        let mut seen = HashSet::new();
        for cand in &candidates {
            if cand.is_file()
                && let Ok(canon) = std::fs::canonicalize(cand)
                && seen.insert(canon.clone())
            {
                found.push(canon);
            }
        }
        match found.len() {
            0 => bail!(
                "Failed to resolve INCLUDE path '{}' — tried {}",
                include_path,
                candidates
                    .iter()
                    .map(|c| c.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
            1 => Ok(found.remove(0)),
            _ => bail!(
                "Ambiguous INCLUDE '{}' — multiple candidates found: {}. \
                 Specify an extension (e.g. .rosy or .fox).",
                include_path,
                found
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
        }
    }

    /// Read, parse, and splice a resolved canonical file into `statements`,
    /// updating `tracker`. Shared by INCLUDE and MODULE since both ultimately
    /// reduce to "treat the file's `BEGIN; ... END;` body as inlined here".
    fn splice_resolved_file(
        canonical: PathBuf,
        statements: &mut Vec<Statement>,
        tracker: &mut IncludeTracker,
    ) -> Result<()> {
        // Idempotency: a file that has already been fully parsed once
        // contributes its declarations exactly once. Subsequent INCLUDEs
        // are silent no-ops, so library files can safely INCLUDE their
        // own dependencies without producing duplicate VARIABLEs when
        // the program also INCLUDEs those dependencies via another path.
        if tracker.completed.contains(&canonical) {
            return Ok(());
        }

        // True cycle detection: only the active recursion stack counts.
        if tracker.in_progress.contains(&canonical) {
            let chain: Vec<String> = tracker
                .in_progress
                .iter()
                .map(|p| p.display().to_string())
                .collect();
            bail!(
                "Circular INCLUDE detected: {} → {}",
                chain.join(" → "),
                canonical.display()
            );
        }

        let included_source = std::fs::read_to_string(&canonical)
            .with_context(|| format!("Failed to read included file '{}'", canonical.display()))?;

        tracker.in_progress.insert(canonical.clone());
        let included_program = crate::syntax_config::with_path(Some(&canonical), || {
            let mut pairs = crate::ast::parse_include(&included_source).with_context(|| {
                format!("Failed to parse included file '{}'", canonical.display())
            })?;
            let program_pair = pairs.next().ok_or_else(|| {
                anyhow::anyhow!("Empty parse result for '{}'", canonical.display())
            })?;
            Program::from_rule_with_includes(program_pair, Some(&canonical), tracker)
        })?;
        tracker.in_progress.remove(&canonical);
        tracker.completed.insert(canonical.clone());

        if let Some(prog) = included_program {
            for mut s in prog.statements {
                if s.source_location.file.is_none() {
                    s.source_location.file = Some(canonical.clone());
                }
                statements.push(s);
            }
        }
        Ok(())
    }

    /// Resolve a `MODULE` statement to a package directory, validate its
    /// manifest, then splice the package's `mod.rosy` like an INCLUDE.
    fn process_module_stmt(
        stmt: &pest::iterators::Pair<Rule>,
        source_path: Option<&Path>,
        statements: &mut Vec<Statement>,
        tracker: &mut IncludeTracker,
    ) -> Result<()> {
        let info = Self::extract_module_info(stmt)?;

        // Step 1: locate the package directory (resolution rules differ per source type).
        let package_dir = match info.source_type {
            ModuleSourceType::Path => {
                let resolved = if Path::new(&info.path).is_absolute() {
                    PathBuf::from(&info.path)
                } else {
                    let base = source_path.and_then(|p| p.parent()).ok_or_else(|| {
                        anyhow::anyhow!(
                            "Cannot resolve relative MODULE PATH '{}' — source file path is unknown \
                             (hint: save the file to disk first)",
                            info.path,
                        )
                    })?;
                    base.join(&info.path)
                };
                std::fs::canonicalize(&resolved).with_context(|| {
                    format!(
                        "MODULE PATH '{}' could not be resolved (looked at '{}')",
                        info.path,
                        resolved.display(),
                    )
                })?
            }
            ModuleSourceType::Github => {
                // Version is required for GITHUB — it pins the tagged Release we grab.
                let version = info.version.as_deref().ok_or_else(|| {
                    anyhow::anyhow!(
                        "MODULE GITHUB '{}' requires a version (the tag of the Release to download)",
                        info.path,
                    )
                })?;

                // Cache key = "<repo>-<version>" so different versions coexist.
                let repo_name = info
                    .path
                    .rsplit('/')
                    .next()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "MODULE GITHUB '{}' is not a valid 'owner/repo' identifier",
                            info.path
                        )
                    })?;
                let cache_dir = PathBuf::from(".rosy_output")
                    .join("packages")
                    .join(format!("{repo_name}-{version}"));

                if !cache_dir.exists() {
                    Self::fetch_github_release(&info.path, version, &cache_dir)?;
                }

                std::fs::canonicalize(&cache_dir).with_context(|| {
                    format!(
                        "Failed to canonicalize package cache directory '{}'",
                        cache_dir.display()
                    )
                })?
            }
        };

        // Step 2: read the package manifest.
        let manifest = RosyToml::read_from(&package_dir)?;

        // Step 3: announce what we're pulling in.
        // Cargo-style action line: bold-green "Grabbing" right-aligned
        // around column 12 to sit flush with main.rs's "Compiling" / "Finished".
        // Bold = \x1b[1m, bright green = \x1b[92m, reset = \x1b[0m.
        eprintln!(
            "\n\x1b[1m\x1b[92m    Grabbing\x1b[0m \x1b[1m{}\x1b[0m v{} from \x1b[36m{}\x1b[0m '{}'",
            manifest.package.name,
            manifest.package.version,
            info.source_type.label(),
            info.path,
        );

        // Step 4: enforce the package's `rosy_version` semver requirement.
        manifest.check_rosy_version_compat(env!("CARGO_PKG_VERSION"))?;

        // Step 5: for PATH, an explicit version on the MODULE statement must
        // match the manifest's `version` exactly. (GITHUB uses the version as
        // a git ref, so the match is the clone itself.)
        if matches!(info.source_type, ModuleSourceType::Path)
            && let Some(requested) = &info.version
            && requested != &manifest.package.version
        {
            bail!(
                "MODULE PATH '{}' requested version '{}' but package '{}' is at version '{}'",
                info.path,
                requested,
                manifest.package.name,
                manifest.package.version,
            );
        }

        // Step 6: behave like INCLUDE on the package's mod.rosy entry point.
        let mod_path = package_dir.join("mod.rosy");
        let canonical = std::fs::canonicalize(&mod_path).with_context(|| {
            format!(
                "Package '{}' is missing 'mod.rosy' at '{}'",
                manifest.package.name,
                mod_path.display(),
            )
        })?;
        Self::splice_resolved_file(canonical, statements, tracker)
    }

    /// Without the `github-modules` feature: refuse with an explanation.
    #[cfg(not(feature = "github-modules"))]
    fn fetch_github_release(owner_repo: &str, version: &str, _dest: &Path) -> Result<()> {
        bail!(
            "MODULE GITHUB '{owner_repo}' {version}: this build of rosy-compiler can't download \
             packages (it was built without the `github-modules` feature); use MODULE PATH, or \
             download the package once with the rosy CLI"
        )
    }

    /// Download and extract a GitHub Release source tarball into `dest`.
    ///
    /// Uses the public archive URL `https://github.com/<owner_repo>/archive/refs/tags/<version>.tar.gz`,
    /// which works for any tagged commit (whether or not a formal Release was
    /// created). The tarball's leading `<repo>-<verstrip>/` directory is
    /// stripped on the fly so files land directly inside `dest`.
    #[cfg(feature = "github-modules")]
    fn fetch_github_release(owner_repo: &str, version: &str, dest: &Path) -> Result<()> {
        use std::io::Read;

        let url = format!("https://github.com/{owner_repo}/archive/refs/tags/{version}.tar.gz");

        eprintln!("\x1b[1m\x1b[92m  Downloading\x1b[0m {url}");

        let agent = ureq::Agent::new_with_config(
            ureq::config::Config::builder()
                .timeout_global(Some(std::time::Duration::from_secs(60)))
                .build(),
        );
        let mut response = agent
            .get(&url)
            .header("User-Agent", "rosy-transpiler")
            .call()
            .with_context(|| format!("Failed to fetch GitHub release tarball '{url}'"))?;

        let status = response.status();
        if status != 200 {
            bail!(
                "GitHub returned HTTP {status} for '{url}' \
                 — check that '{owner_repo}' exists and tag '{version}' is published"
            );
        }

        let mut bytes = Vec::new();
        response
            .body_mut()
            .as_reader()
            .read_to_end(&mut bytes)
            .with_context(|| format!("Failed to read tarball body from '{url}'"))?;

        // Decompress + extract, stripping the GitHub-auto-added top-level dir.
        let gz = flate2::read::GzDecoder::new(bytes.as_slice());
        let mut archive = tar::Archive::new(gz);

        std::fs::create_dir_all(dest).with_context(|| {
            format!("Failed to create extraction directory '{}'", dest.display())
        })?;

        for entry in archive
            .entries()
            .with_context(|| format!("Failed to read entries from tarball '{url}'"))?
        {
            let mut entry =
                entry.with_context(|| format!("Corrupt tar entry in tarball '{url}'"))?;
            let entry_path = entry
                .path()
                .with_context(|| format!("Tar entry has invalid path in '{url}'"))?
                .into_owned();

            // Strip the leading dir component (e.g. "repo-1.0.0/").
            let stripped: PathBuf = entry_path.components().skip(1).collect();
            if stripped.as_os_str().is_empty() {
                continue;
            }
            let target = dest.join(stripped);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("Failed to create '{}'", parent.display()))?;
            }
            entry
                .unpack(&target)
                .with_context(|| format!("Failed to write '{}'", target.display()))?;
        }

        Ok(())
    }

    /// Extract the source-type literal, path string, and optional version
    /// string from a `module_stmt` pest pair.
    fn extract_module_info(pair: &pest::iterators::Pair<Rule>) -> Result<ModuleInfo> {
        // module_stmt = { ^"MODULE" ~ module_source_type ~ string ~ string? ~ semicolon }
        let mut inner = pair.clone().into_inner();

        let source_type_pair = inner
            .next()
            .filter(|p| p.as_rule() == Rule::module_source_type)
            .ok_or_else(|| anyhow::anyhow!("MODULE statement missing source type"))?;
        let source_type = match source_type_pair.as_str().to_uppercase().as_str() {
            "PATH" => ModuleSourceType::Path,
            "GITHUB" => ModuleSourceType::Github,
            other => bail!("Unknown MODULE source type '{}'", other),
        };

        let path = Self::string_pair_to_owned(
            inner
                .next()
                .filter(|p| p.as_rule() == Rule::string)
                .ok_or_else(|| anyhow::anyhow!("MODULE statement missing path string"))?,
        )?;

        let version = match inner.next() {
            Some(p) if p.as_rule() == Rule::string => Some(Self::string_pair_to_owned(p)?),
            _ => None,
        };

        Ok(ModuleInfo {
            source_type,
            path,
            version,
        })
    }

    /// Strip the surrounding quotes from a `string` rule pair (handling both
    /// `"..."` and `'...'` forms, with the standard `''` → `'` unescape).
    fn string_pair_to_owned(string_pair: pest::iterators::Pair<Rule>) -> Result<String> {
        let inner = string_pair
            .into_inner()
            .next()
            .ok_or_else(|| anyhow::anyhow!("Empty string literal"))?;
        let raw = inner.as_str();
        let body = &raw[1..raw.len() - 1];
        Ok(if inner.as_rule() == Rule::old_string {
            body.replace("''", "'")
        } else {
            body.to_string()
        })
    }

    /// Extract the file path string from an `include_stmt` pair.
    fn extract_include_path(pair: &pest::iterators::Pair<Rule>) -> Result<String> {
        // include_stmt = { ^"INCLUDE" ~ string ~ semicolon }
        // string = { new_string | old_string }
        // new_string = @{ "\"" ~ ... ~ "\"" }
        // old_string = @{ "\'" ~ ... ~ "\'" }
        let string_pair = pair
            .clone()
            .into_inner()
            .find(|p| p.as_rule() == Rule::string)
            .ok_or_else(|| anyhow::anyhow!("INCLUDE statement missing path string"))?;

        let inner = string_pair
            .into_inner()
            .next()
            .ok_or_else(|| anyhow::anyhow!("INCLUDE path string is empty"))?;

        let raw = inner.as_str();
        // Strip surrounding quotes (first and last char)
        let path = &raw[1..raw.len() - 1];

        // For old_string (single-quoted), unescape ''  → '
        let path = if inner.as_rule() == Rule::old_string {
            path.replace("''", "'")
        } else {
            path.to_string()
        };

        Ok(path)
    }
}

impl Transpile for Program {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        // A call that aliases one cell to two names asks its callee for an
        // alias variant; the declaration, earlier in the program, emits it
        // on the next pass (see `AliasRegistry`). Without aliased calls this
        // is one pass.
        let mut last = None;
        let (result, _) = repeat_passes(MAX_ALIAS_PASSES, || {
            let mut ctx = context.clone();
            let result = self.transpile_once(&mut ctx);
            let again = ctx.aliases.borrow_mut().end_pass();
            last = Some(ctx);
            (result, again)
        });
        if let Some(ctx) = last {
            *context = ctx;
        }
        result
    }
}

/// Cap on transpile passes. Variants only accumulate and there are finitely
/// many, so the passes end on their own long before this (a call nested
/// one level deeper in variant bodies costs one more pass); even a capped
/// run is consistent, since each call names only variants already emitted.
const MAX_ALIAS_PASSES: usize = 16;

/// Run `pass` until it fails, says no other pass is needed, or has run
/// `max` times. Returns the last result and the number of passes run.
fn repeat_passes<T, E>(
    max: usize,
    mut pass: impl FnMut() -> (Result<T, E>, bool),
) -> (Result<T, E>, usize) {
    let mut count = 0;
    loop {
        let (result, again) = pass();
        count += 1;
        if result.is_err() || !again || count >= max {
            return (result, count);
        }
    }
}

impl Program {
    fn transpile_once(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        let mut serialization = Vec::new();
        let mut errors = Vec::new();
        let mut found: Vec<Option<Binding>> = vec![None; self.bindings.len()];
        for statement in &self.statements {
            match statement.transpile(context) {
                Ok(output) => {
                    serialization.push(output.serialization);
                    // A bound variable is found the first time it is in scope
                    // as a top-level local: right after its declaration, so
                    // an input's value is set before any use.
                    for (index, request) in self.bindings.iter().enumerate() {
                        if found[index].is_some() {
                            continue;
                        }
                        let Some(var) = context.variables.get(&request.name) else {
                            continue;
                        };
                        if var.scope != VariableScope::Local {
                            continue;
                        }
                        let rust_ident = context.rust_ident(&request.name);
                        if request.input {
                            serialization.push(format!(
                                "{rust_ident} = ::core::convert::Into::into({});",
                                binding_input_ident(index)
                            ));
                        }
                        found[index] = Some(Binding {
                            name: request.name.clone(),
                            rust_ident,
                            rust_type: var.data.r#type.as_rust_type(),
                            rosy_type: var.data.r#type.to_string(),
                        });
                    }
                }
                Err(stmt_errors) => {
                    for e in stmt_errors {
                        errors.push(e.context("...while transpiling a top-level statement"));
                    }
                }
            }
        }

        for (request, found) in self.bindings.iter().zip(&found) {
            if found.is_none() {
                errors.push(anyhow::anyhow!(
                    "'{}' is bound to the embedding program, but no top-level \
                     VARIABLE '{}' is declared and used (a variable inside a \
                     PROCEDURE, FUNCTION, LOOP or IF can't be bound)",
                    request.name,
                    request.name
                ));
            }
        }
        if errors.is_empty() {
            *self.found_bindings.borrow_mut() = found.into_iter().flatten().collect();
            Ok(TranspilationOutput {
                serialization: serialization.join("\n"),
                requested_variables: BTreeSet::new(),
                ..Default::default()
            })
        } else {
            Err(errors)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast;
    use crate::program::statements::StmtKind;

    #[test]
    fn repeat_passes_stops_when_no_pass_is_needed() {
        let mut calls = 0;
        let (r, n) = repeat_passes(16, || {
            calls += 1;
            (Ok::<u32, ()>(calls), false)
        });
        assert_eq!((r, n), (Ok(1), 1));
    }

    #[test]
    fn repeat_passes_runs_while_needed() {
        let mut calls = 0;
        let (r, n) = repeat_passes(16, || {
            calls += 1;
            (Ok::<u32, ()>(calls), calls < 3)
        });
        assert_eq!((r, n), (Ok(3), 3));
    }

    #[test]
    fn repeat_passes_stops_on_error() {
        let mut calls = 0;
        let (r, n) = repeat_passes(16, || {
            calls += 1;
            (Err::<(), u32>(calls), true)
        });
        assert_eq!((r, n), (Err(1), 1));
    }

    #[test]
    fn repeat_passes_stops_at_the_cap() {
        let mut calls = 0;
        let (r, n) = repeat_passes(16, || {
            calls += 1;
            assert!(calls <= 100, "repeat_passes ignored its cap");
            (Ok::<u32, ()>(calls), true)
        });
        assert_eq!((r, n), (Ok(16), 16));
    }

    /// Transpile `.fox` source; return the Rust and the number of passes.
    fn transpile_fox_passes(src: &str) -> (String, usize) {
        syntax_config::with_path(Some(Path::new("alias.fox")), || {
            let pair = ast::parse_source(src).unwrap().next().unwrap();
            let mut prog = Program::from_rule_with_includes(
                pair,
                Some(Path::new("alias.fox")),
                &mut IncludeTracker::default(),
            )
            .unwrap()
            .unwrap();
            crate::resolve::TypeResolver::resolve(&mut prog).unwrap();
            let mut ctx = TranspilationInputContext::default();
            let out = prog
                .transpile(&mut ctx)
                .unwrap_or_else(|e| panic!("{e:?}"))
                .serialization;
            let passes = ctx.aliases.borrow().passes();
            (out, passes)
        })
    }

    #[test]
    fn alias_passes_one_without_aliasing() {
        let (code, passes) = transpile_fox_passes(
            "BEGIN; VARIABLE X 1; VARIABLE Y 1;\n\
             PROCEDURE P A B; A := A+1; B := B*10; ENDPROCEDURE;\n\
             P X Y; END;\n",
        );
        assert_eq!(passes, 1, "{code}");
        assert!(!code.contains("__alias_"), "{code}");
    }

    #[test]
    fn alias_passes_two_for_one_aliased_call() {
        // Pass 1 asks for P's variant; pass 2 emits it before the call,
        // which uses it; nothing new is asked for, so pass 2 is final.
        let (code, passes) = transpile_fox_passes(
            "BEGIN; VARIABLE X 1;\n\
             PROCEDURE P A B; A := A+1; B := B*10; ENDPROCEDURE;\n\
             P X X; END;\n",
        );
        assert_eq!(passes, 2, "{code}");
        assert!(code.contains("__proc_P__alias_n_f0("), "{code}");
        assert!(!code.contains("__rosy_dup_arg"), "{code}");
    }

    #[test]
    fn alias_passes_three_for_aliasing_inside_a_variant() {
        // `W2 G` asks for W2's variant (Z is G). Only inside that variant
        // does `P Z G` alias, so P's variant is first asked for on pass 2
        // and emitted on pass 3, when the variant's call uses it.
        let (code, passes) = transpile_fox_passes(
            "BEGIN; VARIABLE G 1;\n\
             PROCEDURE P A B; A := A+1; B := B*10; ENDPROCEDURE;\n\
             PROCEDURE W2 Z; P Z G; ENDPROCEDURE;\n\
             W2 G; END;\n",
        );
        assert_eq!(passes, 3, "{code}");
        assert!(code.contains("__proc_W2__alias_cG("), "{code}");
        assert!(code.contains("__proc_P__alias_n_f0("), "{code}");
        assert!(!code.contains("__rosy_dup_arg"), "{code}");
    }

    #[test]
    fn alias_passes_recursive_variant_used_on_the_next_pass() {
        // RECS's own body asks for RECS's variant (A A). The declaration
        // emits it after the body, so the recursive calls fall back on the
        // pass that first emits it and use it one pass later.
        let (code, passes) = transpile_fox_passes(
            "BEGIN; VARIABLE X 1; VARIABLE Y 1;\n\
             PROCEDURE RECS N A B; IF N>0; A := A+1; B := B*10;\n\
             RECS N-1 A A; ENDIF; ENDPROCEDURE;\n\
             RECS 2 X Y; END;\n",
        );
        assert_eq!(passes, 3, "{code}");
        assert!(!code.contains("__rosy_dup_arg"), "{code}");
    }

    #[test]
    fn nested_procedure_keeps_source_file() {
        let src =
            "BEGIN;\nPROCEDURE OUTER;\nPROCEDURE INNER;\nENDPROCEDURE;\nENDPROCEDURE;\nEND;\n";
        let pair = ast::parse_source(src).unwrap().next().unwrap();
        let path = Path::new("/tmp/nested.rosy");
        let prog =
            Program::from_rule_with_includes(pair, Some(path), &mut IncludeTracker::default())
                .unwrap()
                .unwrap();
        let outer = &prog.statements[0];
        assert_eq!(outer.source_location.file.as_deref(), Some(path));
        let StmtKind::Procedure(p) = &outer.inner else {
            panic!("expected procedure");
        };
        assert_eq!(p.name, "OUTER");
        assert_eq!(p.body[0].source_location.file.as_deref(), Some(path));
    }

    fn include_scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("rosy-include-{}-{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn include_unspecified_extension_errors_when_ambiguous() {
        let dir = include_scratch("ambiguous");
        std::fs::write(dir.join("cosy.fox"), "VARIABLE X;\n").unwrap();
        std::fs::write(dir.join("cosy.rosy"), "BEGIN;\nVARIABLE Y;\nEND;\n").unwrap();
        std::fs::create_dir_all(dir.join("cosy")).unwrap();
        std::fs::write(dir.join("cosy").join("mod.rosy"), "BEGIN;\nEND;\n").unwrap();
        let err = Program::resolve_include_file(&dir.join("cosy"), "cosy")
            .unwrap_err()
            .to_string();
        assert!(err.contains("Ambiguous INCLUDE"), "{err}");
        assert!(err.contains("cosy.fox"), "{err}");
        assert!(err.contains("cosy.rosy"), "{err}");
        assert!(err.contains("mod.rosy"), "{err}");
        assert!(Program::resolve_include_file(&dir.join("only"), "only").is_err());
        std::fs::write(dir.join("only.fox"), "VARIABLE X 1;\n").unwrap();
        assert!(
            Program::resolve_include_file(&dir.join("only"), "only")
                .unwrap()
                .ends_with("only.fox")
        );
    }

    #[test]
    fn include_rosy_from_fox_and_fox_from_rosy() {
        let dir = include_scratch("cross");
        let fox = dir.join("lib.fox");
        let rosy = dir.join("lib.rosy");
        let main_fox = dir.join("main.fox");
        let main_rosy = dir.join("main.rosy");
        std::fs::write(&fox, "VARIABLE XF 1;\nXF := 1;\n").unwrap();
        std::fs::write(&rosy, "BEGIN;\nVARIABLE XR;\nXR := 2;\nEND;\n").unwrap();
        std::fs::write(&main_fox, "INCLUDE 'lib.rosy';\n").unwrap();
        std::fs::write(&main_rosy, "BEGIN;\nINCLUDE 'lib.fox';\nEND;\n").unwrap();

        let fox_src = std::fs::read_to_string(&main_fox).unwrap();
        let pair = crate::syntax_config::with_path(Some(&main_fox), || {
            ast::parse_source(&fox_src).unwrap().next().unwrap()
        });
        let prog =
            Program::from_rule_with_includes(pair, Some(&main_fox), &mut IncludeTracker::default())
                .unwrap()
                .unwrap();
        assert_eq!(prog.statements.len(), 2);
        assert!(
            prog.statements[0]
                .source_location
                .file
                .as_ref()
                .is_some_and(|p| p.ends_with("lib.rosy"))
        );

        let rosy_src = std::fs::read_to_string(&main_rosy).unwrap();
        let pair = crate::syntax_config::with_path(Some(&main_rosy), || {
            ast::parse_source(&rosy_src).unwrap().next().unwrap()
        });
        let prog = Program::from_rule_with_includes(
            pair,
            Some(&main_rosy),
            &mut IncludeTracker::default(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(prog.statements.len(), 2);
        assert!(
            prog.statements[0]
                .source_location
                .file
                .as_ref()
                .is_some_and(|p| p.ends_with("lib.fox"))
        );
    }

    /// rosy-team/rosy#123 finding 46: names declared before an INCLUDE stay
    /// visible inside the included file (the include does not reset them),
    /// and the next top-level program starts afresh.
    #[test]
    fn declared_names_survive_include_and_reset_per_program() {
        let dir = include_scratch("declared");
        let lib = dir.join("lib.fox");
        let main = dir.join("main.fox");
        let other = dir.join("other.fox");
        std::fs::write(&lib, "PROCEDURE P;\nWRITE 6 RE(2);\nENDPROCEDURE;\n").unwrap();
        std::fs::write(&main, "VARIABLE RE 1 3;\nINCLUDE 'lib.fox';\n").unwrap();
        std::fs::write(&other, "WRITE 6 RE(2);\n").unwrap();
        let build = |path: &Path| {
            let src = std::fs::read_to_string(path).unwrap();
            let pair = crate::syntax_config::with_path(Some(path), || {
                ast::parse_source(&src).unwrap().next().unwrap()
            });
            let prog =
                Program::from_rule_with_includes(pair, Some(path), &mut IncludeTracker::default())
                    .unwrap()
                    .unwrap();
            format!("{:?}", prog.statements)
        };
        let main_ast = build(&main);
        assert!(
            main_ast.contains("VarExpr"),
            "RE(2) in lib.fox is the array: {main_ast}"
        );
        assert!(!main_ast.contains("IntrinsicCallExpr"), "{main_ast}");
        let other_ast = build(&other);
        assert!(
            other_ast.contains("IntrinsicCallExpr"),
            "no RE declared in this program: {other_ast}"
        );
    }
}
