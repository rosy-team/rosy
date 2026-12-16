//! # WRITEM Statement
//!
//! Writes the COSY memory contents of a variable into parallel arrays.
//!
//! ## Syntax
//!
//! ```text
//! WRITEM input_var var_info length dp_array int_array da_params;
//! ```
//!
//! ## Arguments (COSY spec: c v c v v v)
//!
//! 1. `input_var`  — any type — the variable being serialized (input, `c`)
//! 2. `var_info`   — VE — receives `[type_code, n, 201309]` (output, `v`)
//! 3. `length`     — RE — allocation hint (input, `c`)
//! 4. `dp_array`   — array — elements 1..n receive the numbers (output, `v`)
//! 5. `int_array`  — array — elements 1..n receive integer data (output, `v`)
//! 6. `da_params`  — receives `[order, nv]` for DA/CD, RE 0 otherwise (output, `v`)
//!
//! The layout is COSY's for RE, ST, LO, CM and VE (see
//! `rosy_lib::core::mem_serial`); DA and CD use Rosy's own.
//!
//! WRITEM followed by READM round-trips correctly.
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/io/writem_readm_typed.rosy"))]
//! ```

use anyhow::{Context, Error, Result, ensure};
use std::collections::BTreeSet;

use crate::{
    ast::*,
    program::{
        expressions::{Expr, core::variable_identifier::VariableIdentifier},
        statements::SourceLocation,
    },
    resolve::{ExprRecipe, ResolutionRule, ScopeContext, TypeResolver},
    transpile::{
        TranspilationInputContext, TranspilationOutput, Transpile, TranspileableStatement,
        add_context_to_all,
    },
};
use rosy_lib::RosyType;

/// AST node for `WRITEM input var_info length dp_array int_array da_params;`.
#[derive(Debug)]
pub struct WritemStatement {
    /// arg 1: the variable to serialize (expr, `c`)
    pub input_expr: Expr,
    /// arg 2: output — variable info VE (variable_identifier, `v`)
    pub var_info: VariableIdentifier,
    /// arg 3: length hint (expr, `c`) — parsed for compatibility; actual length is set by procedure
    #[allow(dead_code)]
    pub length_expr: Expr,
    /// arg 4: output — double-precision payload VE (variable_identifier, `v`)
    pub dp_array: VariableIdentifier,
    /// arg 5: output — integer metadata VE (variable_identifier, `v`)
    pub int_array: VariableIdentifier,
    /// arg 6: output — DA parameters VE (variable_identifier, `v`)
    pub da_params: VariableIdentifier,
}

impl FromRule for WritemStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        ensure!(
            pair.as_rule() == Rule::writem,
            "Expected `writem` rule when building WRITEM statement, found: {:?}",
            pair.as_rule()
        );

        let mut inner = pair.into_inner();

        // arg 1: input expr
        let input_pair = inner.next().context("Missing arg 1 (input) in WRITEM!")?;
        let input_expr = Expr::from_rule(input_pair)
            .context("Failed to parse input expression in WRITEM")?
            .ok_or_else(|| anyhow::anyhow!("Expected input expression in WRITEM"))?;

        // arg 2: var_info variable_identifier
        let var_info_pair = inner
            .next()
            .context("Missing arg 2 (var_info) in WRITEM!")?;
        let var_info = VariableIdentifier::from_rule(var_info_pair)
            .context("Failed to parse var_info identifier in WRITEM")?
            .ok_or_else(|| anyhow::anyhow!("Expected var_info identifier in WRITEM"))?;

        // arg 3: length expr
        let length_pair = inner.next().context("Missing arg 3 (length) in WRITEM!")?;
        let length_expr = Expr::from_rule(length_pair)
            .context("Failed to parse length expression in WRITEM")?
            .ok_or_else(|| anyhow::anyhow!("Expected length expression in WRITEM"))?;

        // arg 4: dp_array variable_identifier
        let dp_pair = inner
            .next()
            .context("Missing arg 4 (dp_array) in WRITEM!")?;
        let dp_array = VariableIdentifier::from_rule(dp_pair)
            .context("Failed to parse dp_array identifier in WRITEM")?
            .ok_or_else(|| anyhow::anyhow!("Expected dp_array identifier in WRITEM"))?;

        // arg 5: int_array variable_identifier
        let int_pair = inner
            .next()
            .context("Missing arg 5 (int_array) in WRITEM!")?;
        let int_array = VariableIdentifier::from_rule(int_pair)
            .context("Failed to parse int_array identifier in WRITEM")?
            .ok_or_else(|| anyhow::anyhow!("Expected int_array identifier in WRITEM"))?;

        // arg 6: da_params variable_identifier
        let da_pair = inner
            .next()
            .context("Missing arg 6 (da_params) in WRITEM!")?;
        let da_params = VariableIdentifier::from_rule(da_pair)
            .context("Failed to parse da_params identifier in WRITEM")?
            .ok_or_else(|| anyhow::anyhow!("Expected da_params identifier in WRITEM"))?;

        Ok(Some(WritemStatement {
            input_expr,
            var_info,
            length_expr,
            dp_array,
            int_array,
            da_params,
        }))
    }
}

impl Transpile for WritemStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        let mut requested_variables = BTreeSet::new();
        let mut errors = Vec::new();

        // Transpile the input expression (the variable being serialized)
        let input_output = match self.input_expr.transpile(context) {
            Ok(o) => {
                requested_variables.extend(o.requested_variables.iter().cloned());
                o
            }
            Err(e) => {
                errors.extend(add_context_to_all(
                    e,
                    "...while transpiling input in WRITEM".to_string(),
                ));
                return Err(errors);
            }
        };

        // Transpile output variable identifiers
        let var_info_output = match self.var_info.transpile(context) {
            Ok(o) => {
                requested_variables.extend(o.requested_variables.iter().cloned());
                o
            }
            Err(e) => {
                errors.extend(add_context_to_all(
                    e,
                    "...while transpiling var_info in WRITEM".to_string(),
                ));
                return Err(errors);
            }
        };

        let dp_output = match self.dp_array.transpile(context) {
            Ok(o) => {
                requested_variables.extend(o.requested_variables.iter().cloned());
                o
            }
            Err(e) => {
                errors.extend(add_context_to_all(
                    e,
                    "...while transpiling dp_array in WRITEM".to_string(),
                ));
                return Err(errors);
            }
        };

        let int_output = match self.int_array.transpile(context) {
            Ok(o) => {
                requested_variables.extend(o.requested_variables.iter().cloned());
                o
            }
            Err(e) => {
                errors.extend(add_context_to_all(
                    e,
                    "...while transpiling int_array in WRITEM".to_string(),
                ));
                return Err(errors);
            }
        };

        let da_output = match self.da_params.transpile(context) {
            Ok(o) => {
                requested_variables.extend(o.requested_variables.iter().cloned());
                o
            }
            Err(e) => {
                errors.extend(add_context_to_all(
                    e,
                    "...while transpiling da_params in WRITEM".to_string(),
                ));
                return Err(errors);
            }
        };

        if !errors.is_empty() {
            return Err(errors);
        }

        // VI and DPAR take whole values, DP and IN get their first n
        // elements set (COSY's layout; see rosy_lib::core::mem_serial).
        let serialization = format!(
            "rosy_lib::core::mem_serial::writem_store({}, {}, {}, {}, {})?;",
            input_output.as_ref(),
            var_info_output.as_mut_ref(),
            dp_output.as_mut_ref(),
            int_output.as_mut_ref(),
            da_output.as_mut_ref(),
        );

        Ok(TranspilationOutput {
            serialization,
            requested_variables,
            ..Default::default()
        })
    }
}

/// VI and DPAR (and READM's output) receive whatever type the value has:
/// in COSY syntax they are ANY cells, like other COSY output cells; in Rosy
/// syntax an undeclared-type cell gets `fallback`.
pub(crate) fn wire_mem_cell(
    name: &str,
    fallback: Option<RosyType>,
    resolver: &mut TypeResolver,
    ctx: &mut ScopeContext,
    stmt: &str,
) {
    let Some(slot) = ctx.variables.get(name).cloned() else {
        return;
    };
    let Some(node) = resolver.nodes.get_mut(&slot) else {
        return;
    };
    if matches!(node.rule, ResolutionRule::Explicit(_)) {
        return;
    }
    if crate::syntax_config::is_cosy_syntax() {
        node.rule = ResolutionRule::InferredFrom {
            recipe: ExprRecipe::Literal(RosyType::ANY()),
            reason: format!("{stmt} output (COSY cell)"),
        };
        node.resolved = Some(RosyType::ANY());
        node.depends_on.clear();
    } else if let Some(t) = fallback
        && matches!(node.rule, ResolutionRule::Unresolved)
    {
        node.rule = ResolutionRule::InferredFrom {
            recipe: ExprRecipe::Literal(t),
            reason: format!("{stmt} output"),
        };
    }
}

impl TranspileableStatement for WritemStatement {
    fn wire_inference_edges(
        &self,
        resolver: &mut TypeResolver,
        ctx: &mut ScopeContext,
        _source_location: SourceLocation,
    ) -> Option<Result<()>> {
        if let Err(e) = resolver.discover_expr_function_calls(&self.input_expr, ctx) {
            return Some(Err(
                e.context("...while discovering function calls in WRITEM")
            ));
        }
        if self.var_info.paren_groups.is_empty() && self.var_info.bracket_indices.is_empty() {
            wire_mem_cell(
                &self.var_info.name,
                Some(RosyType::VE()),
                resolver,
                ctx,
                "WRITEM",
            );
        }
        if self.da_params.paren_groups.is_empty() && self.da_params.bracket_indices.is_empty() {
            wire_mem_cell(&self.da_params.name, None, resolver, ctx, "WRITEM");
        }
        Some(Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use crate::api::{TranspileOptions, transpile_source};

    /// rosy-team/rosy#123 finding 23: only a whole variable named as VI,
    /// DPAR or READM's destination becomes an ANY cell; an array element
    /// there leaves the array's own type alone (a RE array stays
    /// `Vec<f64>`).
    #[test]
    fn element_outputs_keep_the_array_type() {
        // Procedure locals: there COSY arrays of reals are typed `Vec<f64>`.
        let src = "PROCEDURE RUN;\n\
                   VARIABLE X 1; VARIABLE Y 1 3; VARIABLE P 1 2; VARIABLE C 1 2;\n\
                   VARIABLE VI 10; VARIABLE DP 1 20; VARIABLE IN 1 20; VARIABLE DPAR 10;\n\
                   X := 2.5; Y(1) := 9; P(2) := 1; C(1) := 1;\n\
                   WRITEM X VI 20 DP IN DPAR;\n\
                   WRITEM X C(2) 20 DP IN P(1);\n\
                   READM Y(3) VI 20 DP IN DPAR;\n\
                   ENDPROCEDURE;\nRUN;\n";
        let body = transpile_source(
            src,
            None,
            TranspileOptions {
                cosy_syntax: true,
                ..Default::default()
            },
        )
        .unwrap()
        .body;
        for array in ["Y", "P", "C"] {
            assert!(
                body.contains(&format!("mut {array}: Vec<f64>")),
                "{array} should stay a RE array:\n{body}"
            );
        }
        for cell in ["VI", "DPAR"] {
            assert!(
                body.contains(&format!("mut {cell}: RosyValue")),
                "{cell} should be an ANY cell:\n{body}"
            );
        }
    }
}
