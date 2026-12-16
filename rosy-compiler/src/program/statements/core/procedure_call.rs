//! # Procedure Call Statement
//!
//! Invokes a user-defined procedure with arguments.
//!
//! ## Syntax
//!
//! ```text
//! PROCNAME arg1 [arg2 ...];
//! ```
//!
//! ## Note
//!
//! Arguments are passed by mutable reference. The procedure may modify
//! the caller's variables.
//!
//! ## Example
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/core/procedure_call.rosy"))]
//! ```

use anyhow::{Context, Error, Result, anyhow, ensure};
use std::collections::BTreeSet;

use crate::{
    ast::*,
    program::{expressions::Expr, statements::SourceLocation},
    resolve::{ScopeContext, TypeResolver},
    transpile::*,
};
use rosy_lib::{RosyBaseType, RosyType};

/// COSY's graphics procedures (Programmer's Manual 10.2, Appendix A.4, CLEAR
/// through GUISET) that Rosy compiles to nothing. Any other unknown procedure
/// is an error, as in COSY (`### ERROR, UNKNOWN COMMAND`).
///
/// GRMIMA is the one with outputs (the six extreme coordinates of a graphics
/// object), and skipping it leaves them unchanged. It stays on the list
/// because cosy.fox's plotting procedure PG calls it, and Rosy never builds a
/// graphics object for it to measure.
const SKIPPABLE_GRAPHICS_PROCS: &[&str] = &[
    "CLEAR", "GRMOVE", "GRDRAW", "GRDOT", "GRTRI", "GRPOLY", "GRCURV", "GRCHAR", "GRCOLR",
    "GRWDTH", "GRPROJ", "GRZOOM", "GRMIMA", "GREPS", "GRSTYL", "GROUTF", "GUISET",
];

fn is_skippable_graphics_proc(name: &str) -> bool {
    SKIPPABLE_GRAPHICS_PROCS
        .iter()
        .any(|p| p.eq_ignore_ascii_case(name))
}

/// AST node for a procedure call statement.
#[derive(Debug)]
pub struct ProcedureCallStatement {
    pub name: String,
    pub args: Vec<Expr>,
    raw: String,
}

impl FromRule for ProcedureCallStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        ensure!(
            pair.as_rule() == Rule::procedure_call,
            "Expected `procedure_call` rule when building procedure call statement, found: {:?}",
            pair.as_rule()
        );

        let raw = pair.as_str().to_string();
        let mut inner = pair.into_inner();
        let name = inner
            .next()
            .context("Missing procedure name in procedure call!")?
            .as_str()
            .to_string();

        let mut args = Vec::new();
        // Collect all remaining arguments (expressions)
        for arg_pair in inner {
            if arg_pair.as_rule() == Rule::semicolon {
                break;
            }

            let expr = Expr::from_rule(arg_pair)
                .context("Failed to build expression in procedure call!")?
                .ok_or_else(|| anyhow::anyhow!("Expected expression in procedure call"))?;
            args.push(expr);
        }

        Ok(Some(ProcedureCallStatement { name, args, raw }))
    }
}

fn split_raw_call_args(raw: &str, name: &str) -> Vec<String> {
    let mut src = raw.trim();
    if src.ends_with(';') {
        src = &src[..src.len() - 1];
    }
    src = src.strip_prefix(name).unwrap_or(src).trim_start();

    let mut args = Vec::new();
    let mut current = String::new();
    let mut depth = 0i32;
    let mut quote: Option<char> = None;

    for ch in src.chars() {
        if let Some(q) = quote {
            current.push(ch);
            if ch == q {
                quote = None;
            }
            continue;
        }

        match ch {
            '\'' | '"' => {
                quote = Some(ch);
                current.push(ch);
            }
            '(' | '[' => {
                depth += 1;
                current.push(ch);
            }
            ')' | ']' => {
                depth -= 1;
                current.push(ch);
            }
            ch if ch.is_whitespace() && depth == 0 => {
                if !current.trim().is_empty() {
                    args.push(current.trim().to_string());
                    current.clear();
                }
            }
            _ => current.push(ch),
        }
    }

    if !current.trim().is_empty() {
        args.push(current.trim().to_string());
    }

    args
}

fn parse_expr_arg(src: &str) -> Result<Expr> {
    let pair = crate::ast::parse_expr(src)
        .with_context(|| format!("Failed to parse procedure argument '{src}'"))?
        .next()
        .ok_or_else(|| anyhow!("Expected expression in procedure argument '{src}'"))?;
    Expr::from_rule(pair)?
        .ok_or_else(|| anyhow!("Expected expression in procedure argument '{src}'"))
}

fn procedure_arg_accepts(expected: &RosyType, provided: &RosyType) -> bool {
    expected == provided
        || (expected.dimensions == 0
            && provided.dimensions == 0
            && expected.base_type == RosyBaseType::DA
            && provided.base_type == RosyBaseType::RE)
}

fn promote_arg_to_expected(
    arg_output: &TranspilationOutput,
    provided_type: &RosyType,
    expected_type: &RosyType,
) -> Option<String> {
    if expected_type.dimensions == 0
        && provided_type.dimensions == 0
        && expected_type.base_type == RosyBaseType::DA
        && provided_type.base_type == RosyBaseType::RE
    {
        Some(format!(
            "DA::constant({})",
            arg_output.as_owned(provided_type)
        ))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pest::Parser;

    #[test]
    fn procedure_call_splits_negative_numeric_argument() {
        let pair = CosyParser::parse(Rule::procedure_call, "DP 10 90 -0.05;")
            .expect("procedure call should parse")
            .next()
            .expect("missing procedure_call pair");
        let call = ProcedureCallStatement::from_rule(pair)
            .expect("procedure call should build")
            .expect("procedure call should be present");

        assert_eq!(call.name, "DP");
        assert_eq!(
            split_raw_call_args(&call.raw, &call.name),
            vec!["10", "90", "-0.05"]
        );
    }

    #[test]
    fn procedure_call_accepts_leading_dot_numeric_arguments() {
        let pair = CosyParser::parse(Rule::procedure_call, "MQ .1 Q .05;")
            .expect("procedure call should parse")
            .next()
            .expect("missing procedure_call pair");
        let call = ProcedureCallStatement::from_rule(pair)
            .expect("procedure call should build")
            .expect("procedure call should be present");

        assert_eq!(call.name, "MQ");
        assert_eq!(
            split_raw_call_args(&call.raw, &call.name),
            vec![".1", "Q", ".05"]
        );
    }
}

impl Transpile for ProcedureCallStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        // Start by checking that the procedure exists
        let proc_context = match context.procedures.get(&self.name) {
            Some(ctx) => ctx,
            None => {
                if let Some(why) = crate::program::statements::pstore::unknown_statement_error(&self.name) {
                    return Err(vec![anyhow!("{why}")]);
                }
                if crate::syntax_config::is_cosy_syntax() && is_skippable_graphics_proc(&self.name)
                {
                    // Graphics output Rosy doesn't draw. These only build or
                    // configure a picture, so skipping them changes no number.
                    return Ok(TranspilationOutput {
                        serialization: format!("/* COSY graphics proc {} skipped */", self.name),
                        ..Default::default()
                    });
                }
                let hint = context.procedure_hint(&self.name);
                return Err(vec![anyhow!(
                    "procedure '{}' is not defined in this scope!{}",
                    self.name,
                    hint
                )]);
            }
        }
        .clone();
        context.note_call(&proc_context.decl_id);

        let fallback_args;
        let args = if proc_context.args.len() > self.args.len() {
            let raw_args = split_raw_call_args(&self.raw, &self.name);
            if raw_args.len() == proc_context.args.len() {
                fallback_args = raw_args
                    .iter()
                    .map(|arg| parse_expr_arg(arg))
                    .collect::<Result<Vec<_>>>()
                    .map_err(|e| vec![e])?;
                &fallback_args
            } else {
                &self.args
            }
        } else {
            &self.args
        };

        // Check that the number of arguments is correct
        if proc_context.args.len() != args.len() {
            return Err(vec![anyhow!(
                "procedure '{}' expects {} arguments, but {} were provided!",
                self.name,
                proc_context.args.len(),
                args.len()
            )]);
        }
        let mut errors = Vec::new();
        let mut requested_variables = BTreeSet::new();
        let mut serialized_args = Vec::new();
        let mut prelude_decls: Vec<String> = Vec::new();
        let mut writeback_decls: Vec<String> = Vec::new();
        // Serialize the requested variables from the procedure context
        for var in &proc_context.requested_variables {
            // Names that are both a capture and an arg are loc-split
            // (`H` vs `__loc_H`). Always pass the outer capture; the arg
            // is supplied separately below.
            // rosy_mpi_context is the same `&mut RosyMPIContext` shape at
            // top-level (via the template's indirection) and inside procedure
            // bodies (as a parameter). Pass the binding bare and let Rust
            // auto-reborrow; the surrounding scope's request propagation
            // happens via line 281's `requested_variables.extend(...)`.
            if var == crate::transpile::MPI_CONTEXT_KEY {
                serialized_args.push("rosy_mpi_context".to_string());
                continue;
            }

            let var_data = context.variables.get(var).ok_or(vec![anyhow!(
                "Could not find variable '{}' requested by procedure '{}'",
                var,
                self.name
            )])?;

            let child_ty = proc_context
                .requested_types
                .get(var)
                .cloned()
                .unwrap_or(var_data.data.r#type);
            let use_outer = context.pass_outer_cell(var, &child_ty, &proc_context.inner_shadows);
            let (provided, cap_scope, rust_name) = if use_outer {
                let outer = context.outer_bindings.get(var).unwrap_or(var_data);
                (
                    outer.data.r#type,
                    VariableScope::Higher,
                    outer.data.name.clone(),
                )
            } else {
                (
                    var_data.data.r#type,
                    var_data.scope.clone(),
                    context.rust_ident(var),
                )
            };
            let (pre, pass, wb) = emit_pass_as(&rust_name, &provided, &child_ty, cap_scope);
            prelude_decls.extend(pre);
            writeback_decls.extend(wb);
            serialized_args.push(pass);
        }
        for name in proc_context.loc_shadows.keys() {
            let rust = context.shadow_param_name(name);
            let pass = match context.variables.get(name).map(|v| v.scope.clone()) {
                Some(VariableScope::Local) => format!("&mut {rust}"),
                _ => rust,
            };
            serialized_args.push(pass);
        }

        // COSY passes variables by reference. When this call binds one cell
        // to two of the callee's names (`P X X`, or `Q G` where Q captures
        // G), call the callee's alias variant, whose body spells both names
        // as one rust parameter (see `AliasRegistry`). Until the declaration
        // has emitted that variant, fall back to copy-in/copy-out below.
        let alias_pattern = detect_alias_pattern(
            context,
            &proc_context.requested_variables,
            &proc_context.requested_types,
            &proc_context.inner_shadows,
            &proc_context.args,
            args,
        )
        .filter(|pattern| {
            context
                .aliases
                .borrow_mut()
                .request(&proc_context.decl_id, pattern)
        });
        let is_aliased = |i: usize| {
            alias_pattern
                .as_ref()
                .is_some_and(|p| p[i] != AliasTarget::Own)
        };

        // See expressions/core/var_expr/mod.rs for the symmetric design rationale.
        // Two call-site borrow hazards lower to the same fix — pre-evaluate
        // offending args into fresh local temps:
        //   (a) bare-variable duplicates (E0499: two `&mut <var>`)
        //   (b) mixed mut/shared in one arg list (E0502: `&mut *X` somewhere
        //       overlapping a `&*X` baked into another arg's expression)
        let mut first_occurrence: std::collections::HashMap<String, usize> =
            std::collections::HashMap::new();
        let mut prelude_overrides: std::collections::HashMap<usize, String> =
            std::collections::HashMap::new();

        // Captured globals already occupy a mut slot. An explicit arg
        // with the same *rust* name is a duplicate (LINE(..., PLOC, ..., PLOC)).
        // A rosy arg that shadows a typed-differently outer (`__loc_B` vs `B`)
        // is not a duplicate.
        for var in &proc_context.requested_variables {
            let child_ty = proc_context
                .requested_types
                .get(var)
                .cloned()
                .or_else(|| context.variables.get(var).map(|v| v.data.r#type));
            let rust = if child_ty
                .as_ref()
                .is_some_and(|t| context.pass_outer_cell(var, t, &proc_context.inner_shadows))
            {
                context
                    .outer_bindings
                    .get(var)
                    .map(|o| o.data.name.clone())
                    .unwrap_or_else(|| var.clone())
            } else {
                context.rust_ident(var)
            };
            first_occurrence.insert(rust, usize::MAX);
        }

        // Pass 1 — record (a) bare-variable duplicates.
        for (i, arg_expr) in args.iter().enumerate() {
            if is_aliased(i) {
                continue;
            }
            if let Some(arg_name) = arg_expr.as_bare_variable_name() {
                let rust = context.rust_ident(arg_name);
                if first_occurrence.contains_key(&rust) {
                    if let Some(var_data) = context.variables.get(arg_name) {
                        let temp_name = format!("__rosy_dup_arg_{}", i);
                        let (value_expr, writeback) = match var_data.scope {
                            VariableScope::Higher | VariableScope::Arg => (
                                format!("(*{rust}).clone()"),
                                format!("*{rust} = {temp_name};"),
                            ),
                            VariableScope::Local => {
                                (format!("{rust}.clone()"), format!("{rust} = {temp_name};"))
                            }
                        };
                        prelude_decls.push(format!("let mut {} = {};", temp_name, value_expr));
                        prelude_overrides.insert(i, format!("&mut {}", temp_name));
                        writeback_decls.push(writeback);
                    }
                } else {
                    first_occurrence.insert(rust, i);
                }
            }
        }

        // Add the manual arguments
        for (i, arg_expr) in args.iter().enumerate() {
            match arg_expr.transpile(context) {
                Ok(arg_output) if is_aliased(i) => {
                    // The variant reaches this cell through another name.
                    requested_variables.extend(arg_output.requested_variables);
                }
                Ok(arg_output) => {
                    // Check the type is correct
                    let provided_type = arg_expr.type_of(context).map_err(|e| vec![e])?;
                    let expected_type = proc_context
                        .args
                        .get(i)
                        .ok_or(vec![anyhow!(
                            "procedure '{}' expects {} arguments, but {} were provided!",
                            self.name,
                            proc_context.args.len(),
                            args.len()
                        )])?
                        .r#type;
                    if let Some(promoted) =
                        promote_arg_to_expected(&arg_output, &provided_type, &expected_type)
                    {
                        let temp_name = format!("__rosy_arg_tmp_{}", i);
                        prelude_decls.push(format!("let mut {} = {};", temp_name, promoted));
                        serialized_args.push(format!("&mut {}", temp_name));
                        requested_variables.extend(arg_output.requested_variables);
                    } else if !types_compatible(&provided_type, &expected_type)
                        && !procedure_arg_accepts(&expected_type, &provided_type)
                    {
                        if crate::syntax_config::is_cosy_syntax() {
                            if let Some(name) = arg_expr.as_bare_variable_name() {
                                let scope = context
                                    .variables
                                    .get(name)
                                    .map(|v| v.scope.clone())
                                    .unwrap_or(VariableScope::Local);
                                let (pre, pass, wb) =
                                    emit_pass_as(name, &provided_type, &expected_type, scope);
                                prelude_decls.extend(pre);
                                writeback_decls.extend(wb);
                                serialized_args.push(pass);
                                requested_variables.extend(arg_output.requested_variables);
                            } else {
                                let temp_name = format!("__rosy_arg_tmp_{}", i);
                                prelude_decls.push(format!(
                                    "let mut {} = {};",
                                    temp_name,
                                    cosy_arg_copy(
                                        arg_output.as_owned(&provided_type),
                                        &provided_type
                                    )
                                ));
                                serialized_args.push(format!("&mut {}", temp_name));
                                requested_variables.extend(arg_output.requested_variables);
                            }
                        } else {
                            errors.push(anyhow!(
                            "procedure '{}' expects argument {} ('{}') to be of type '{}', but type '{}' was provided!",
                            self.name, i+1, proc_context.args[i].name, expected_type, provided_type
                        ));
                        }
                    } else if needs_box_as_any(&provided_type, &expected_type) {
                        let temp_name = format!("__rosy_any_arg_{}", i);
                        let mut owned = arg_output.as_owned(&provided_type);
                        if arg_expr.as_bare_variable_name().is_none() {
                            owned = cosy_arg_copy(owned, &provided_type);
                        }
                        prelude_decls.push(format!(
                            "let mut {} = RosyValue::from({});",
                            temp_name, owned
                        ));
                        serialized_args.push(format!("&mut {}", temp_name));
                        requested_variables.extend(arg_output.requested_variables);
                        if let Some(name) = arg_expr.as_bare_variable_name() {
                            let rust = context.rust_ident(name);
                            let star = match context.variables.get(name).map(|v| v.scope.clone()) {
                                Some(VariableScope::Local) | None => "",
                                Some(VariableScope::Arg | VariableScope::Higher) => "*",
                            };
                            writeback_decls.push(format!(
                                "{star}{rust} = {};",
                                emit_unwrap_rosy_value(temp_name.clone(), &provided_type)
                            ));
                        }
                    } else if provided_type.is_any() && !expected_type.is_any() {
                        let temp_name = format!("__rosy_unany_arg_{}", i);
                        let mut owned = arg_output.as_owned(&provided_type);
                        if arg_expr.as_bare_variable_name().is_none() {
                            owned = cosy_arg_copy(owned, &provided_type);
                        }
                        prelude_decls.push(format!(
                            "let mut {} = {};",
                            temp_name,
                            emit_unwrap_rosy_value(owned, &expected_type)
                        ));
                        serialized_args.push(format!("&mut {}", temp_name));
                        requested_variables.extend(arg_output.requested_variables);
                        if let Some(name) = arg_expr.as_bare_variable_name() {
                            let star = match context.variables.get(name).map(|v| v.scope.clone()) {
                                Some(VariableScope::Local) | None => "",
                                Some(VariableScope::Arg | VariableScope::Higher) => "*",
                            };
                            let (pre, wb) = unany_writeback(
                                &temp_name,
                                &format!("{star}{}", context.rust_ident(name)),
                                &expected_type,
                            );
                            prelude_decls.extend(pre);
                            writeback_decls.extend(wb);
                        }
                    } else if let Some(override_serialization) = prelude_overrides.remove(&i) {
                        // (a) bare-variable duplicate.
                        serialized_args.push(override_serialization);
                        requested_variables.extend(arg_output.requested_variables);
                    } else if arg_expr.as_bare_variable_name().is_some() {
                        // Bare-variable first-occurrence — use as_mut_ref()
                        // so a Ref-kind arg (already `&mut T`) becomes
                        // `&mut *X` (a fresh reborrow) instead of
                        // `&mut <&mut T>`.
                        serialized_args.push(arg_output.as_mut_ref());
                        requested_variables.extend(arg_output.requested_variables);
                    } else {
                        // (b) Non-bare arg: pre-evaluate so any borrows the
                        // expression takes are released before the call.
                        let temp_name = format!("__rosy_arg_tmp_{}", i);
                        let owned = arg_output.as_owned(&expected_type);
                        let value_serial = if super::assign::expr_is_copy_clean(arg_expr, context) {
                            owned
                        } else {
                            cosy_arg_copy(owned, &expected_type)
                        };
                        prelude_decls.push(format!("let mut {} = {};", temp_name, value_serial));
                        serialized_args.push(format!("&mut {}", temp_name));
                        requested_variables.extend(arg_output.requested_variables);
                    }
                }
                Err(arg_errors) => {
                    for e in arg_errors {
                        errors.push(e.context(format!(
                            "...while transpiling argument {} for procedure '{}'",
                            i + 1,
                            self.name
                        )));
                    }
                }
            }
        }

        // Serialize the entire procedure (wrap in a block when any prelude
        // temps are needed so they're scoped to this single call). Writebacks
        // run *after* the call to copy duplicate-arg clones back into their
        // source variables (see writeback_decls comment above).
        let declared = context
            .procedures
            .declared_key(&self.name)
            .unwrap_or(self.name.as_str());
        let mut rust_name = if proc_context.cosy_syntax {
            format!("__proc_{declared}")
        } else {
            declared.to_string()
        };
        if let Some(pattern) = &alias_pattern {
            rust_name.push_str(&alias_suffix(pattern));
        }
        let call = format!(
            "{}({}).context(\"...while calling procedure '{}'\")?;",
            rust_name,
            serialized_args.join(", "),
            self.name
        );
        let serialization = if prelude_decls.is_empty() && writeback_decls.is_empty() {
            call
        } else {
            format!(
                "{{ {} {} {} }}",
                prelude_decls.join(" "),
                call,
                writeback_decls.join(" ")
            )
        };
        if errors.is_empty() {
            // Transitive global capture: see matching comment in
            // expressions/core/var_expr/mod.rs. The procedure's own
            // captured globals must propagate up to the caller's signature,
            // otherwise nested calls fail to resolve their globals.
            requested_variables.extend(proc_context.requested_variables.iter().cloned());
            Ok(TranspilationOutput {
                serialization,
                requested_variables,
                ..Default::default()
            })
        } else {
            Err(errors)
        }
    }
}

/// An untyped (ANY) variable handed to a typed formal goes in as a
/// converted copy, `temp`. COSY passes the variable itself, so what the
/// routine stores there must land in it: after the call the copy is
/// stored back into `cell` (spelled with its `*`), but only when the
/// routine changed it, so a cell the routine only read keeps its own kind
/// (a real given to a DA formal stays a real). Arrays are not written back.
pub fn unany_writeback(temp: &str, cell: &str, expected: &RosyType) -> (Vec<String>, Vec<String>) {
    if expected.dimensions != 0 {
        return (Vec::new(), Vec::new());
    }
    let before = format!("{temp}_in");
    (
        vec![format!("let {before} = {temp}.clone();")],
        vec![format!(
            "if {temp} != {before} {{ {cell} = RosyValue::from({temp}); }}"
        )],
    )
}

/// COSY hands a procedure an argument that is not a bare variable (`P X+0`,
/// `P A(I)`) as a copy (foxy's COPY): a DA loses its terms above the
/// momentary DANOT order and its coefficients below DAEPS, a CD its terms
/// above DANOT. A bare variable is passed as itself.
fn cosy_arg_copy(value: String, ty: &RosyType) -> String {
    if ty.dimensions == 0
        && matches!(
            ty.base_type,
            RosyBaseType::DA | RosyBaseType::CD | RosyBaseType::ANY
        )
    {
        format!("rosy_lib::rosy_cosy_copy({value})")
    } else {
        value
    }
}

impl TranspileableStatement for ProcedureCallStatement {
    fn wire_inference_edges(
        &self,
        resolver: &mut TypeResolver,
        ctx: &mut ScopeContext,
        _source_location: SourceLocation,
    ) -> Option<Result<()>> {
        Some(resolver.discover_call_site_deps(&self.name, &self.args, false, ctx))
    }
}
