//! # DAINT Statement (DA Integration)
//!
//! Integrates a DA vector array in place with respect to a variable index.
//! Terms that would exceed the truncation order are dropped.
//!
//! ## Syntax
//!
//! ```text
//! DAINT da_var var_index;
//! ```
//!
//! Arguments:
//! 1. `da_var`    (DA array, in/out) — DA vector to integrate in place
//! 2. `var_index` (RE, integer)      — 1-based index of the variable to integrate w.r.t.
//!
//! COSY's form `DAINT index input result;` is accepted too and writes
//! `result`. Both truncate at the momentary DANOT order. In a `.fox` file
//! it is COSY's DAINT (`rosy_daint_cosy`): the input may be a real, a
//! complex number, a DA or a CD (the result is a DA, or a CD for complex
//! input), the index is rounded and its sign ignored. In a `.rosy` file it
//! takes a DA or DA array, as the 2-argument form.
//!
//! ## Example
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/da/daint.rosy"))]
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

/// AST node for `DAINT da_var var_index;`.
#[derive(Debug)]
pub struct DaintStatement {
    pub da_expr: Expr,
    pub index_expr: Expr,
    /// COSY `DAINT index input dest` writes dest. Rosy 2-arg is in-place.
    pub dest_expr: Option<Expr>,
    /// The 3-argument form in a `.fox` file: COSY's DAINT.
    pub cosy: bool,
}

impl FromRule for DaintStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        ensure!(
            pair.as_rule() == Rule::daint,
            "Expected `daint` rule when building DAINT statement, found: {:?}",
            pair.as_rule()
        );

        let mut inner = pair.into_inner();

        let a = Expr::from_rule(inner.next().context("Missing first DAINT arg")?)?
            .ok_or_else(|| anyhow::anyhow!("Expected first DAINT arg"))?;
        let b = Expr::from_rule(inner.next().context("Missing second DAINT arg")?)?
            .ok_or_else(|| anyhow::anyhow!("Expected second DAINT arg"))?;
        let third = inner
            .next()
            .filter(|p| p.as_rule() != Rule::semicolon)
            .map(|p| Expr::from_rule(p))
            .transpose()?
            .flatten();

        let (index_expr, da_expr, dest_expr) = if third.is_some() {
            (a, b, third)
        } else {
            (b, a, None)
        };

        let cosy = dest_expr.is_some() && crate::syntax_config::is_cosy_syntax();
        Ok(Some(DaintStatement {
            da_expr,
            index_expr,
            dest_expr,
            cosy,
        }))
    }
}

impl Transpile for DaintStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        let mut requested_variables = BTreeSet::new();

        let da_output = self.da_expr.transpile(context).map_err(|e| {
            add_context_to_all(e, "...while transpiling da_var in DAINT".to_string())
        })?;
        requested_variables.extend(da_output.requested_variables.iter().cloned());

        let index_output = self.index_expr.transpile(context).map_err(|e| {
            add_context_to_all(e, "...while transpiling var_index in DAINT".to_string())
        })?;
        requested_variables.extend(index_output.requested_variables.iter().cloned());

        let serialization = if let (Some(dest), true) = (&self.dest_expr, self.cosy) {
            let dest_mut =
                super::output_mut_ref(dest, "G", "DAINT", context, &mut requested_variables)?;
            // The input is read before G is written, so F may be G.
            format!(
                "{{ let __daint_in = rosy_lib::DaCdSrc::da_cd_value({}); rosy_lib::core::da_ops::rosy_daint_cosy(rosy_as_f64(&({})), &__daint_in, {})?; }}",
                da_output.as_ref(),
                index_output.as_value(),
                dest_mut,
            )
        } else if let Some(dest) = &self.dest_expr {
            let dest_out = dest.transpile(context).map_err(|e| {
                add_context_to_all(e, "...while transpiling dest in DAINT".to_string())
            })?;
            requested_variables.extend(dest_out.requested_variables.iter().cloned());
            // COSY `DAINT i in out`: integrate a copy of `in` and store it in
            // `out` through `AsDaDst`, which takes a DA or DA array variable
            // and an ANY cell alike (and `in` may be `out`).
            format!(
                "{{ let mut __daint = rosy_lib::rosy_da_input({}); rosy_lib::core::da_ops::rosy_daint(&mut __daint, rosy_as_usize(&({})))?; rosy_lib::rosy_store_da({}, __daint); }}",
                da_output.as_ref(),
                index_output.as_value(),
                dest_out.as_mut_ref(),
            )
        } else {
            format!(
                "rosy_lib::core::da_ops::rosy_daint({}, rosy_as_usize(&({})))?;",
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

impl TranspileableStatement for DaintStatement {
    // The output cell holds a DA (an ANY cell in COSY syntax), so an
    // untyped destination is not left a real that silently drops it.
    fn wire_inference_edges(
        &self,
        resolver: &mut crate::resolve::TypeResolver,
        ctx: &mut crate::resolve::ScopeContext,
        _source_location: crate::program::statements::SourceLocation,
    ) -> Option<Result<()>> {
        let dest = self.dest_expr.as_ref()?;
        if self.cosy {
            use crate::resolve::ExprRecipe;
            use crate::transpile::TranspileableExpr;
            // As for DADER: record what G may receive, F's type times a DA
            // (a CD for a CD or complex F), so a cell that also gets a DA
            // elsewhere is not narrowed to a DA that cannot take the CD.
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
        }
        super::wire_da_result_cell(dest, resolver, ctx, "DAINT");
        Some(Ok(()))
    }
}
