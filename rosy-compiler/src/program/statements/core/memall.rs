//! # MEMALL Statement
//!
//! In COSY, the number of words in use in its memory pool. Rosy has no COSY
//! memory pool, so MEMALL always gives 0 (MEMFRE gives `isize::MAX`), and
//! the first MEMALL or MEMFRE prints a one-time warning to stderr
//! (rosy-team/rosy#123 finding 25; `rosy_lib::core::memory`).
//!
//! ## Syntax
//!
//! ```text
//! MEMALL v;
//! ```
//!
//! ## Example
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/core/memall.rosy"))]
//! ```

use anyhow::{Context, Error, Result, ensure};
use std::collections::BTreeSet;

use crate::{
    ast::*, program::expressions::core::variable_identifier::VariableIdentifier, transpile::*,
};

#[derive(Debug)]
pub struct MemallStatement {
    pub identifier: VariableIdentifier,
}

impl FromRule for MemallStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        ensure!(
            pair.as_rule() == Rule::memall,
            "Expected `memall` rule when building MEMALL statement, found: {:?}",
            pair.as_rule()
        );

        let mut inner = pair.into_inner();

        let expr_pair = inner
            .next()
            .context("Missing variable expression in MEMALL!")?;
        let identifier = VariableIdentifier::from_rule(expr_pair)
            .context("Failed to build variable identifier in MEMALL")?
            .ok_or_else(|| anyhow::anyhow!("Expected variable identifier in MEMALL"))?;

        Ok(Some(MemallStatement { identifier }))
    }
}

impl Transpile for MemallStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        let mut requested_variables = BTreeSet::new();

        let output = self.identifier.transpile(context).map_err(|e| {
            add_context_to_all(e, "...while transpiling identifier in MEMALL".to_string())
        })?;
        requested_variables.extend(output.requested_variables.clone());

        // Always 0: Rosy has no COSY memory pool.
        // An ANY destination (an untyped cell or an element of an ANY array)
        // takes a RosyValue.
        let rhs = if crate::transpile::TranspileableExpr::type_of(&self.identifier, context)
            .is_ok_and(|t| t.is_any())
        {
            "RosyValue::from(rosy_memall())"
        } else {
            "rosy_memall()"
        };
        let serialization = format!("{} = {rhs};", output.as_place());

        Ok(TranspilationOutput {
            serialization,
            requested_variables,
            ..Default::default()
        })
    }
}

impl TranspileableStatement for MemallStatement {}
