//! # LFALSE Statement
//!
//! Returns the logical value false, assigning `false` to the given variable.
//!
//! ## Syntax
//!
//! ```text
//! LFALSE v;
//! ```
//!
//! ## Example
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/core/lfalse.rosy"))]
//! ```

use anyhow::{Context, Error, Result, ensure};
use std::collections::BTreeSet;

use crate::{
    ast::*, program::expressions::core::variable_identifier::VariableIdentifier, transpile::*,
};

#[derive(Debug)]
pub struct LfalseStatement {
    pub identifier: VariableIdentifier,
}

impl FromRule for LfalseStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        ensure!(
            pair.as_rule() == Rule::lfalse,
            "Expected `lfalse` rule when building LFALSE statement, found: {:?}",
            pair.as_rule()
        );

        let mut inner = pair.into_inner();

        let expr_pair = inner
            .next()
            .context("Missing variable expression in LFALSE!")?;
        let identifier = VariableIdentifier::from_rule(expr_pair)
            .context("Failed to build variable identifier in LFALSE")?
            .ok_or_else(|| anyhow::anyhow!("Expected variable identifier in LFALSE"))?;

        Ok(Some(LfalseStatement { identifier }))
    }
}

impl Transpile for LfalseStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        let mut requested_variables = BTreeSet::new();

        let output = self.identifier.transpile(context).map_err(|e| {
            add_context_to_all(e, "...while transpiling identifier in LFALSE".to_string())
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

        let dest_ty = context
            .variables
            .get(&self.identifier.name)
            .map(|v| v.data.r#type)
            .unwrap_or_else(rosy_lib::RosyType::LO);
        let rhs = if dest_ty.is_any() {
            "RosyValue::from(false)"
        } else if dest_ty == rosy_lib::RosyType::RE() {
            "0.0"
        } else {
            "false"
        };
        let serialization = format!("{}{} = {};", dereference, output.serialization, rhs);

        Ok(TranspilationOutput {
            serialization,
            requested_variables,
            ..Default::default()
        })
    }
}

impl TranspileableStatement for LfalseStatement {
    fn wire_inference_edges(
        &self,
        resolver: &mut crate::compiler::resolve::TypeResolver,
        ctx: &mut crate::compiler::resolve::ScopeContext,
        source_location: crate::program::statements::SourceLocation,
    ) -> Option<Result<()>> {
        resolver.note_dest_store(
            &self.identifier.name,
            self.identifier.num_index_dimensions(),
            rosy_lib::RosyType::LO(),
            "LFALSE dest: a logical",
            ctx,
            source_location,
        );
        Some(Ok(()))
    }
}
