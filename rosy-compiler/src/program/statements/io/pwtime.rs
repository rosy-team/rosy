//! # PWTIME Statement
//!
//! Returns the elapsed wall-clock time in seconds since program start.
//!
//! ## Syntax
//!
//! ```text
//! PWTIME v;
//! ```
//!
//! ## Example
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/io/pwtime.rosy"))]
//! ```

use anyhow::{Context, Error, Result, ensure};
use std::collections::BTreeSet;

use crate::{
    ast::*,
    program::expressions::core::variable_identifier::VariableIdentifier,
    transpile::{
        TranspilationInputContext, TranspilationOutput, Transpile, TranspileableStatement,
        add_context_to_all,
    },
};

#[derive(Debug)]
pub struct PwtimeStatement {
    pub identifier: VariableIdentifier,
}

impl FromRule for PwtimeStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        ensure!(
            pair.as_rule() == Rule::pwtime,
            "Expected `pwtime` rule when building PWTIME statement, found: {:?}",
            pair.as_rule()
        );

        let mut inner = pair.into_inner();

        let expr_pair = inner
            .next()
            .context("Missing variable expression in PWTIME!")?;
        let identifier = VariableIdentifier::from_rule(expr_pair)
            .context("Failed to build variable identifier in PWTIME")?
            .ok_or_else(|| anyhow::anyhow!("Expected variable identifier in PWTIME"))?;

        Ok(Some(PwtimeStatement { identifier }))
    }
}

impl Transpile for PwtimeStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        let mut requested_variables = BTreeSet::new();

        let output = self.identifier.transpile(context).map_err(|e| {
            add_context_to_all(e, "...while transpiling identifier in PWTIME".to_string())
        })?;
        requested_variables.extend(output.requested_variables.clone());

        // Use the timer helper from the output template so PWTIME works in
        // generated function/procedure bodies as well as the main wrapper.
        // An ANY destination (an untyped cell or an element of an ANY array)
        // takes a RosyValue.
        let rhs = if crate::transpile::TranspileableExpr::type_of(&self.identifier, context)
            .is_ok_and(|t| t.is_any())
        {
            "RosyValue::from(rosy_elapsed_seconds())"
        } else {
            "rosy_elapsed_seconds()"
        };
        let serialization = format!("{} = {rhs};", output.as_place());

        Ok(TranspilationOutput {
            serialization,
            requested_variables,
            ..Default::default()
        })
    }
}

impl TranspileableStatement for PwtimeStatement {}
