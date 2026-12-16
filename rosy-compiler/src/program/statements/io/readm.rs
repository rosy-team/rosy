//! # READM Statement
//!
//! Reads arrays (produced by WRITEM) back into a Rosy variable.
//!
//! ## Syntax
//!
//! ```text
//! READM output_var var_info length dp_array int_array da_params;
//! ```
//!
//! ## Arguments (COSY spec: v c c c c c)
//!
//! 1. `output_var` — any type — the variable being populated (output, `v`)
//! 2. `var_info`   — VE — `[type_code, length, version]` (input, `c`)
//! 3. `length`     — RE — number of entries in dp_array (input, `c`)
//! 4. `dp_array`   — VE — double-precision payload (input, `c`)
//! 5. `int_array`  — VE — integer metadata (input, `c`)
//! 6. `da_params`  — VE — DA parameters (input, `c`)
//!
//! READM is the inverse of WRITEM and round-trips correctly.
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/io/writem_readm_typed.rosy"))]
//! ```
//!
//! ## Fixes applied (vs original implementation)
//! - Bounds check before `var_info[1]` is no longer needed in transpiler code
//!   since `readm()` impls now read `var_info[1]` internally with a bounds check.
//! - Type code validation: each `RosyReadm` impl checks the type code in var_info\[0\].
//! - DA/CD config compatibility: checked inside `RosyReadm` impls.
//! - `length_expr` requested_variables are now propagated (fix #5).
//! - The `length` argument is passed as `_length` since the authoritative length
//!   is taken from `var_info[1]` by the impls; passing it avoids the double-eval
//!   issue that existed when the transpiler computed `{var_info_s}[1]` twice.

use anyhow::{Context, Error, Result, ensure};
use std::collections::BTreeSet;

use crate::{
    ast::*,
    program::{
        expressions::{Expr, core::variable_identifier::VariableIdentifier},
        statements::SourceLocation,
    },
    resolve::{ScopeContext, TypeResolver},
    transpile::{
        TranspilationInputContext, TranspilationOutput, Transpile, TranspileableStatement,
        add_context_to_all,
    },
};

/// AST node for `READM output_var var_info length dp_array int_array da_params;`.
#[derive(Debug)]
pub struct ReadmStatement {
    /// arg 1: output variable (variable_identifier, `v`)
    pub output_var: VariableIdentifier,
    /// arg 2: var_info input (expr, `c`)
    pub var_info_expr: Expr,
    /// arg 3: length (expr, `c`)
    pub length_expr: Expr,
    /// arg 4: dp_array (expr, `c`)
    pub dp_array_expr: Expr,
    /// arg 5: int_array (expr, `c`)
    pub int_array_expr: Expr,
    /// arg 6: da_params (expr, `c`)
    pub da_params_expr: Expr,
}

impl FromRule for ReadmStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        ensure!(
            pair.as_rule() == Rule::readm,
            "Expected `readm` rule when building READM statement, found: {:?}",
            pair.as_rule()
        );

        let mut inner = pair.into_inner();

        // arg 1: output variable
        let out_pair = inner
            .next()
            .context("Missing arg 1 (output_var) in READM!")?;
        let output_var = VariableIdentifier::from_rule(out_pair)
            .context("Failed to parse output variable in READM")?
            .ok_or_else(|| anyhow::anyhow!("Expected output variable in READM"))?;

        // arg 2: var_info
        let vi_pair = inner.next().context("Missing arg 2 (var_info) in READM!")?;
        let var_info_expr = Expr::from_rule(vi_pair)
            .context("Failed to parse var_info expression in READM")?
            .ok_or_else(|| anyhow::anyhow!("Expected var_info expression in READM"))?;

        // arg 3: length
        let len_pair = inner.next().context("Missing arg 3 (length) in READM!")?;
        let length_expr = Expr::from_rule(len_pair)
            .context("Failed to parse length expression in READM")?
            .ok_or_else(|| anyhow::anyhow!("Expected length expression in READM"))?;

        // arg 4: dp_array
        let dp_pair = inner.next().context("Missing arg 4 (dp_array) in READM!")?;
        let dp_array_expr = Expr::from_rule(dp_pair)
            .context("Failed to parse dp_array expression in READM")?
            .ok_or_else(|| anyhow::anyhow!("Expected dp_array expression in READM"))?;

        // arg 5: int_array
        let int_pair = inner
            .next()
            .context("Missing arg 5 (int_array) in READM!")?;
        let int_array_expr = Expr::from_rule(int_pair)
            .context("Failed to parse int_array expression in READM")?
            .ok_or_else(|| anyhow::anyhow!("Expected int_array expression in READM"))?;

        // arg 6: da_params
        let da_pair = inner
            .next()
            .context("Missing arg 6 (da_params) in READM!")?;
        let da_params_expr = Expr::from_rule(da_pair)
            .context("Failed to parse da_params expression in READM")?
            .ok_or_else(|| anyhow::anyhow!("Expected da_params expression in READM"))?;

        Ok(Some(ReadmStatement {
            output_var,
            var_info_expr,
            length_expr,
            dp_array_expr,
            int_array_expr,
            da_params_expr,
        }))
    }
}

impl Transpile for ReadmStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        let mut requested_variables = BTreeSet::new();
        let mut errors = Vec::new();

        // Transpile output variable (we need its lvalue and its Rust type)
        let out_output = match self.output_var.transpile(context) {
            Ok(o) => {
                requested_variables.extend(o.requested_variables.iter().cloned());
                o
            }
            Err(e) => {
                errors.extend(add_context_to_all(
                    e,
                    "...while transpiling output_var in READM".to_string(),
                ));
                return Err(errors);
            }
        };

        // Helper: transpile a single expression, accumulating errors and requested_variables.
        let mut macro_transpile = |expr: &Expr,
                                   label: &str,
                                   errors: &mut Vec<Error>,
                                   reqs: &mut BTreeSet<String>|
         -> Option<String> {
            match expr.transpile(context) {
                Ok(o) => {
                    reqs.extend(o.requested_variables.iter().cloned());
                    Some(o.as_ref())
                }
                Err(e) => {
                    errors.extend(add_context_to_all(
                        e,
                        format!("...while transpiling {label} in READM"),
                    ));
                    None
                }
            }
        };

        let var_info_s = macro_transpile(
            &self.var_info_expr,
            "var_info",
            &mut errors,
            &mut requested_variables,
        );
        // Fix #5: propagate length_expr requested_variables
        let length_s = macro_transpile(
            &self.length_expr,
            "length",
            &mut errors,
            &mut requested_variables,
        );
        let dp_s = macro_transpile(
            &self.dp_array_expr,
            "dp_array",
            &mut errors,
            &mut requested_variables,
        );
        let int_s = macro_transpile(
            &self.int_array_expr,
            "int_array",
            &mut errors,
            &mut requested_variables,
        );
        let da_s = macro_transpile(
            &self.da_params_expr,
            "da_params",
            &mut errors,
            &mut requested_variables,
        );

        if !errors.is_empty() {
            return Err(errors);
        }

        let var_info_s = var_info_s.unwrap();
        let length_s = length_s.unwrap();
        let dp_s = dp_s.unwrap();
        let int_s = int_s.unwrap();
        let da_s = da_s.unwrap();

        // The output's own type picks the RosyReadm impl (ANY dispatches on
        // the stored type code).
        let serialization = format!(
            "rosy_lib::core::mem_serial::readm_load({}, {var_info_s}, rosy_as_f64({length_s}), \
             {dp_s}, {int_s}, {da_s})?;",
            out_output.as_mut_ref(),
        );

        Ok(TranspilationOutput {
            serialization,
            requested_variables,
            ..Default::default()
        })
    }
}

impl TranspileableStatement for ReadmStatement {
    fn wire_inference_edges(
        &self,
        resolver: &mut TypeResolver,
        ctx: &mut ScopeContext,
        _source_location: SourceLocation,
    ) -> Option<Result<()>> {
        for e in [
            &self.var_info_expr,
            &self.length_expr,
            &self.dp_array_expr,
            &self.int_array_expr,
            &self.da_params_expr,
        ] {
            if let Err(err) = resolver.discover_expr_function_calls(e, ctx) {
                return Some(Err(
                    err.context("...while discovering function calls in READM")
                ));
            }
        }
        if self.output_var.paren_groups.is_empty() && self.output_var.bracket_indices.is_empty() {
            super::writem::wire_mem_cell(&self.output_var.name, None, resolver, ctx, "READM");
        }
        Some(Ok(()))
    }
}
