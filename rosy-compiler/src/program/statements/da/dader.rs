//! # DADER Statement (DA Partial Derivative)
//!
//! Differentiates a DA with respect to a variable.
//!
//! ## Syntax
//!
//! ```text
//! DADER da_var var_index;      { Rosy syntax (.rosy) }
//! DADER i F G;                 { COSY syntax (.fox) }
//! ```
//!
//! Rosy syntax: `da_var` (DA or DA array, in/out) is differentiated in
//! place with respect to variable `var_index` (1-based).
//!
//! > **COSY note**: in a `.fox` file DADER takes COSY's arguments and
//! > computes COSY's result (rosy-team/rosy#123 finding 36): `G` (any
//! > variable) gets the derivative of `F` (DA or CD; G has F's type) with
//! > respect to x_i. As in COSY 10.2, `i` is rounded and its sign ignored,
//! > `i` = 0 stops (`$$$ ERROR IN DADER, VARIABLE NUMBER IS 0`), `i` above
//! > the number of variables or a real/complex `F` gives zero, `F` may also
//! > be `G`, and nothing is truncated at the momentary DANOT order. Rosy's
//! > two-argument form is not accepted in a `.fox` file, nor COSY's in a
//! > `.rosy` file.
//!
//! ## Example
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/da/dader.rosy"))]
//! ```

use anyhow::{Context, Error, Result, ensure};
use std::collections::BTreeSet;

use crate::{
    ast::*,
    program::expressions::Expr,
    transpile::{
        TranspilationInputContext, TranspilationOutput, Transpile, TranspileableStatement,
        add_context_to_all,
    },
};

/// AST node for `DADER da_var var_index;` (Rosy) or `DADER i F G;` (COSY).
#[derive(Debug)]
pub struct DaderStatement {
    /// The DA (Rosy: differentiated in place; COSY: the input F).
    pub da_expr: Expr,
    pub index_expr: Expr,
    /// COSY's result G; `None` for Rosy's in-place form.
    pub cosy_dest: Option<Expr>,
}

impl FromRule for DaderStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        ensure!(
            pair.as_rule() == Rule::dader,
            "Expected `dader` rule when building DADER statement, found: {:?}",
            pair.as_rule()
        );

        let (mut args, cosy) =
            super::cosy_or_rosy_args(pair, "DADER", "DADER da_var var_index", "DADER i F G")?;
        let stmt = if cosy {
            let dest = args.pop();
            let da_expr = args.pop().context("Missing F in DADER")?;
            let index_expr = args.pop().context("Missing i in DADER")?;
            DaderStatement {
                da_expr,
                index_expr,
                cosy_dest: dest,
            }
        } else {
            let index_expr = args.pop().context("Missing var_index in DADER")?;
            let da_expr = args.pop().context("Missing da_var in DADER")?;
            DaderStatement {
                da_expr,
                index_expr,
                cosy_dest: None,
            }
        };
        Ok(Some(stmt))
    }
}

impl Transpile for DaderStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        let mut requested_variables = BTreeSet::new();

        let da_output = self.da_expr.transpile(context).map_err(|e| {
            add_context_to_all(e, "...while transpiling da_var in DADER".to_string())
        })?;
        requested_variables.extend(da_output.requested_variables.iter().cloned());

        let index_output = self.index_expr.transpile(context).map_err(|e| {
            add_context_to_all(e, "...while transpiling var_index in DADER".to_string())
        })?;
        requested_variables.extend(index_output.requested_variables.iter().cloned());

        let serialization = if let Some(dest) = &self.cosy_dest {
            let dest_mut =
                super::output_mut_ref(dest, "G", "DADER", context, &mut requested_variables)?;
            // The input is read before G is written, so F may be G.
            format!(
                "{{ let __dader_in = rosy_lib::DaCdSrc::da_cd_value({}); rosy_lib::core::da_ops::rosy_dader_cosy(rosy_as_f64(&({})), &__dader_in, {})?; }}",
                da_output.as_ref(),
                index_output.as_value(),
                dest_mut,
            )
        } else {
            format!(
                "rosy_lib::core::da_ops::rosy_dader({}, rosy_as_usize(&({})))?;",
                da_output.as_mut_ref(),
                index_output.as_value(),
            )
        };

        Ok(TranspilationOutput {
            serialization,
            requested_variables,
            ..Default::default()
        })
    }
}

impl TranspileableStatement for DaderStatement {
    // COSY's result cell holds a DA or a CD.
    fn wire_inference_edges(
        &self,
        resolver: &mut crate::resolve::TypeResolver,
        ctx: &mut crate::resolve::ScopeContext,
        _source_location: crate::program::statements::SourceLocation,
    ) -> Option<Result<()>> {
        use crate::resolve::ExprRecipe;
        use crate::transpile::TranspileableExpr;
        let dest = self.cosy_dest.as_ref()?;
        // Record what G may receive: F's type times a DA, i.e. a DA for a
        // DA or real F and a CD for a CD or complex F. A cell that also
        // gets a DA elsewhere is narrowed to a DA at the end unless one of
        // its recorded values is a CD, and a DA cell cannot take the CD
        // derivative. Only the recipe is recorded: this alone must not
        // make the cell (or a procedure's formal) a DA.
        if let Some(slot) = dest
            .as_bare_variable_name()
            .and_then(|name| ctx.variables.get(name).cloned())
        {
            let mut deps = std::collections::HashSet::new();
            let input = self.da_expr.build_expr_recipe(resolver, ctx, &mut deps);
            let result = ExprRecipe::BinaryOp {
                op: rosy_lib::BinaryOp::Mult,
                left: Box::new(input),
                right: Box::new(ExprRecipe::Literal(rosy_lib::RosyType::DA())),
            };
            if let Some(node) = resolver.nodes.get_mut(&slot) {
                node.assign_recipes.push(result);
            }
        }
        super::wire_da_result_cell(dest, resolver, ctx, "DADER");
        Some(Ok(()))
    }
}
