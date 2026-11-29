//! # MEMWRT Statement
//!
//! COSY writes its memory table to the unit. Rosy has no COSY memory pool, so
//! MEMWRT writes one line to the unit instead, `MEMWRT is not supported in Rosy
//! (no COSY memory pool to dump)` (rosy-team/rosy#123 finding 25;
//! `rosy_lib::core::memory`). It is not an error: programs call it for
//! diagnostics only.
//!
//! ## Syntax
//!
//! ```text
//! MEMWRT unit;
//! ```
//!
//! ## Example
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/core/memwrt.rosy"))]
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

/// AST node for `MEMWRT c;`.
#[derive(Debug)]
pub struct MemwrtStatement {
    pub unit_expr: Expr,
}

impl FromRule for MemwrtStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        ensure!(
            pair.as_rule() == Rule::memwrt,
            "Expected `memwrt` rule when building MEMWRT statement, found: {:?}",
            pair.as_rule()
        );

        let mut inner = pair.into_inner();

        let unit_pair = inner.next().context("Missing unit expression in MEMWRT!")?;
        let unit_expr = Expr::from_rule(unit_pair)
            .context("Failed to build unit expression in MEMWRT")?
            .ok_or_else(|| anyhow::anyhow!("Expected unit expression in MEMWRT"))?;

        Ok(Some(MemwrtStatement { unit_expr }))
    }
}

impl Transpile for MemwrtStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        let mut requested_variables = BTreeSet::new();

        let unit_output = self.unit_expr.transpile(context).map_err(|e| {
            add_context_to_all(
                e,
                "...while transpiling unit expression in MEMWRT".to_string(),
            )
        })?;
        requested_variables.extend(unit_output.requested_variables.iter().cloned());

        // No COSY memory pool to write: say so on the unit.
        let serialization = format!(
            "rosy_lib::core::memory::rosy_mem_unsupported({}, \"MEMWRT\")?;",
            unit_output.as_value(),
        );

        Ok(TranspilationOutput {
            serialization,
            requested_variables,
            ..Default::default()
        })
    }
}

impl TranspileableStatement for MemwrtStatement {}
