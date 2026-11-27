//! # READ Statement
//!
//! Reads a value from a unit (file or console) into a variable.
//!
//! ## Syntax
//!
//! ```text
//! READ unit variable;
//! ```
//!
//! ## Example
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/io/read.rosy"))]
//! ```

use anyhow::{Context, Error, Result, anyhow, ensure};
use std::collections::BTreeSet;

use crate::{
    ast::*,
    program::expressions::{Expr, core::variable_identifier::VariableIdentifier},
    transpile::{
        TranspilationInputContext, TranspilationOutput, Transpile, TranspileableExpr,
        TranspileableStatement, VariableScope, add_context_to_all,
    },
};

/// AST node for the `READ unit variable;` statement.
#[derive(Debug)]
pub struct ReadStatement {
    pub unit: Expr,
    pub identifier: VariableIdentifier,
}

impl FromRule for ReadStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        ensure!(
            pair.as_rule() == Rule::read,
            "Expected `read` rule when building read statement, found: {:?}",
            pair.as_rule()
        );

        let mut inner = pair.into_inner();

        let unit_pair = inner
            .next()
            .context("Missing unit expression in `read` statement!")?;
        let unit = Expr::from_rule(unit_pair)
            .context("Failed to build unit expression in `read` statement!")?
            .ok_or_else(|| anyhow::anyhow!("Expected unit expression in `read` statement"))?;

        let identifier = VariableIdentifier::from_rule(
            inner
                .next()
                .context("Missing second token `variable_identifier`!")?,
        )
        .context("...while building variable identifier for read statement")?
        .ok_or_else(|| anyhow::anyhow!("Expected variable identifier for read statement"))?;

        Ok(Some(ReadStatement { unit, identifier }))
    }
}
impl Transpile for ReadStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        let mut requested_variables = BTreeSet::new();
        let mut errors = Vec::new();

        // Serialize the identifier
        let serialized_variable_identifier = match self.identifier.transpile(context) {
            Ok(output) => {
                requested_variables.extend(output.requested_variables);
                output.serialization
            }
            Err(vec_err) => {
                for err in vec_err {
                    errors.push(err.context(format!(
                        "...while transpiling identifier expression for READ into '{}'",
                        self.identifier.name
                    )));
                }
                String::new() // dummy value to collect more errors
            }
        };

        // Get the variable type and ensure it's compatible with READ
        let variable_type = match self.identifier.type_of(context) {
            Ok(var_type) => var_type,
            Err(e) => {
                errors.push(e.context(format!(
                    "...while determining type of variable identifier for READ into '{}'",
                    self.identifier.name
                )));
                return Err(errors); // Cannot continue without the type
            }
        };
        if !rosy_lib::intrinsics::from_st::can_be_obtained(&variable_type) {
            errors.push(anyhow!(
                "Cannot READ into variable '{}' of type {}!",
                self.identifier.name,
                variable_type
            ));
            return Err(errors); // Cannot continue if the type is incompatible
        }

        // Serialize the variable type
        let serialized_variable_type = variable_type.as_rust_type();

        // Transpile unit expression
        let unit_output = self.unit.transpile(context).map_err(|e| {
            add_context_to_all(
                e,
                "...while transpiling unit expression in READ".to_string(),
            )
        })?;
        requested_variables.extend(unit_output.requested_variables.iter().cloned());

        // Arg and Higher bindings are `&mut T`. A local is the value itself.
        let dereference = match context
            .variables
            .get(&self.identifier.name)
            .map(|v| v.scope.clone())
        {
            Some(VariableScope::Arg) => "*".to_string(),
            Some(VariableScope::Higher) => {
                requested_variables.insert(self.identifier.name.clone());
                "*".to_string()
            }
            _ => String::new(),
        };

        // Runtime dispatch on unit value
        let serialization = format!(
            "{{ let __rosy_unit = ({}).round() as i64; \
            if __rosy_unit == 5 {{ \
                {deref}{dest} = rosy_lib::intrinsics::from_st::from_stdin::<{typ}>().context(\"Failed to READ into {name}\")?; \
            }} else {{ \
                {deref}{dest} = match rosy_lib::core::file_io::rosy_read_record_from_unit(__rosy_unit as u64)? {{ \
                    Some(__rosy_read_str) => <{typ} as rosy_lib::intrinsics::from_st::RosyFromST>::rosy_from_st(__rosy_read_str)\
                        .context(\"Failed to parse value from file unit into {name}\")?, \
                    None => <{typ} as rosy_lib::intrinsics::from_st::RosyFromST>::rosy_at_end_of_file()\
                        .context(\"Failed to READ into {name}\")?, \
                }}; \
            }} }}",
            unit_output.as_value(),
            deref = dereference,
            dest = serialized_variable_identifier,
            typ = serialized_variable_type,
            name = self.identifier.name,
        );
        if errors.is_empty() {
            Ok(TranspilationOutput {
                serialization,
                requested_variables,
                ..Default::default()
            })
        } else {
            Err(errors)
        }
    }
}

impl TranspileableStatement for ReadStatement {
    fn wire_inference_edges(
        &self,
        resolver: &mut crate::compiler::resolve::TypeResolver,
        ctx: &mut crate::compiler::resolve::ScopeContext,
        source_location: crate::program::statements::SourceLocation,
    ) -> Option<Result<()>> {
        resolver.note_dest_store(
            &self.identifier.name,
            self.identifier.num_index_dimensions(),
            rosy_lib::RosyType::ANY(),
            "READ dest: a real or a string, by the text (COSY cell)",
            ctx,
            source_location,
        );
        Some(Ok(()))
    }
}
