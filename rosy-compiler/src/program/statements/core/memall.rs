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

        let dereference = match context
            .variables
            .get(&self.identifier.name)
            .ok_or_else(|| {
                vec![anyhow::anyhow!(
                    "Variable '{}' is not defined in this scope!",
                    self.identifier.name
                )]
            })?
            .scope
        {
            VariableScope::Local => "",
            VariableScope::Arg => "*",
            VariableScope::Higher => {
                requested_variables.insert(self.identifier.name.clone());
                "*"
            }
        };

        // Always 0: Rosy has no COSY memory pool.
        let serialization = format!("{}{} = rosy_memall();", dereference, output.serialization);

        Ok(TranspilationOutput {
            serialization,
            requested_variables,
            ..Default::default()
        })
    }
}

impl TranspileableStatement for MemallStatement {}
