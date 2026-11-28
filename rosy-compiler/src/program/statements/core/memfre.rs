//! # MEMFRE Statement
//!
//! In COSY, the number of free words in its memory pool. Rosy has no COSY
//! memory pool, so MEMFRE always gives `isize::MAX` (9.2E18): a program's
//! "is there room?" test passes, and the number can't pass for a reading.
//! The first MEMALL or MEMFRE prints a one-time warning to stderr
//! (rosy-team/rosy#123 finding 25; `rosy_lib::core::memory`).
//!
//! ## Syntax
//!
//! ```text
//! MEMFRE v;
//! ```
//!
//! ## Example
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/core/memfre.rosy"))]
//! ```

use anyhow::{Context, Error, Result, ensure};
use std::collections::BTreeSet;

use crate::{
    ast::*, program::expressions::core::variable_identifier::VariableIdentifier, transpile::*,
};

#[derive(Debug)]
pub struct MemfreStatement {
    pub identifier: VariableIdentifier,
}

impl FromRule for MemfreStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        ensure!(
            pair.as_rule() == Rule::memfre,
            "Expected `memfre` rule when building MEMFRE statement, found: {:?}",
            pair.as_rule()
        );

        let mut inner = pair.into_inner();

        let expr_pair = inner
            .next()
            .context("Missing variable expression in MEMFRE!")?;
        let identifier = VariableIdentifier::from_rule(expr_pair)
            .context("Failed to build variable identifier in MEMFRE")?
            .ok_or_else(|| anyhow::anyhow!("Expected variable identifier in MEMFRE"))?;

        Ok(Some(MemfreStatement { identifier }))
    }
}

impl Transpile for MemfreStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        let mut requested_variables = BTreeSet::new();

        let output = self.identifier.transpile(context).map_err(|e| {
            add_context_to_all(e, "...while transpiling identifier in MEMFRE".to_string())
        })?;
        requested_variables.extend(output.requested_variables.clone());

        // Approximate "available budget" as isize::MAX minus current physical usage.
        // Always isize::MAX: Rosy has no COSY memory pool.
        // An ANY destination (an untyped cell or an element of an ANY array)
        // takes a RosyValue.
        let rhs = if crate::transpile::TranspileableExpr::type_of(&self.identifier, context)
            .is_ok_and(|t| t.is_any())
        {
            "RosyValue::from(rosy_memfre())"
        } else {
            "rosy_memfre()"
        };
        let serialization = format!("{} = {rhs};", output.as_place());

        Ok(TranspilationOutput {
            serialization,
            requested_variables,
            ..Default::default()
        })
    }
}

impl TranspileableStatement for MemfreStatement {}
