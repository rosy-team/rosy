//! # DAFILT Statement (DA Filter)
//!
//! Filters a DA or CD vector through the template DA vector specified by DAFSET.
//! A coefficient is kept only if the corresponding monomial is nonzero in the template.
//!
//! ## Syntax
//!
//! ```text
//! DAFILT input result;
//! ```
//!
//! ## Example
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/da/dafilt.rosy"))]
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

/// AST node for the `DAFILT input result;` filter statement.
#[derive(Debug)]
pub struct DafiltStatement {
    pub input: Expr,
    pub result: Expr,
}

impl FromRule for DafiltStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        ensure!(
            pair.as_rule() == Rule::dafilt,
            "Expected `dafilt` rule when building DAFILT statement, found: {:?}",
            pair.as_rule()
        );

        let mut inner = pair.into_inner();

        let input_pair = inner
            .next()
            .context("Missing input parameter in DAFILT statement!")?;
        let input = Expr::from_rule(input_pair)
            .context("Failed to build input expression in DAFILT statement!")?
            .ok_or_else(|| anyhow::anyhow!("Expected input expression in DAFILT statement"))?;

        let result_pair = inner
            .next()
            .context("Missing result parameter in DAFILT statement!")?;
        let result = Expr::from_rule(result_pair)
            .context("Failed to build result expression in DAFILT statement!")?
            .ok_or_else(|| anyhow::anyhow!("Expected result expression in DAFILT statement"))?;

        Ok(Some(DafiltStatement { input, result }))
    }
}

impl Transpile for DafiltStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        let mut requested_variables = BTreeSet::new();

        let input_output = self.input.transpile(context).map_err(|e| {
            add_context_to_all(e, "...while transpiling input in DAFILT".to_string())
        })?;
        requested_variables.extend(input_output.requested_variables.iter().cloned());

        let result_output = self.result.transpile(context).map_err(|e| {
            add_context_to_all(e, "...while transpiling result in DAFILT".to_string())
        })?;
        requested_variables.extend(result_output.requested_variables.iter().cloned());

        let result_ref = result_output.as_mut_ref();

        let serialization = format!(
            // The input is copied out first, so `DAFILT G G` (input and
            // result the same variable, as COSY allows) borrows cleanly.
            "{{ let __dafilt_in = rosy_lib::rosy_da_input({}); rosy_lib::core::da_ops::rosy_dafilt(&__dafilt_in, {result_ref})?; }}",
            input_output.as_ref(),
        );

        Ok(TranspilationOutput {
            serialization,
            requested_variables,
            ..Default::default()
        })
    }
}

impl TranspileableStatement for DafiltStatement {
    // The output cell holds a DA (an ANY cell in COSY syntax), so an
    // untyped destination is not left a real that silently drops it.
    fn wire_inference_edges(
        &self,
        resolver: &mut crate::resolve::TypeResolver,
        ctx: &mut crate::resolve::ScopeContext,
        _source_location: crate::program::statements::SourceLocation,
    ) -> Option<Result<()>> {
        super::wire_da_result_cell(&self.result, resolver, ctx, "DAFILT");
        Some(Ok(()))
    }
}
