//! # PSSUM
//!
//! The sum, over all processes, of each process's first `count` values,
//! correctly rounded: the exact sum rounded once, so it does not depend on how
//! many processes there are or how the values are spread over them (a plain
//! loop would give 0.6000000000000001 for the example below).
//!
//! With the environment variable `ROSY_PS_ORDERED_SUM` set, it instead adds
//! one value per owned particle in particle-number order, as a one-process
//! loop would. That gathers every value on every process and is for
//! comparisons only; `PSSUMSEQ` does the same without the gathering.
//!
//! ## Syntax
//!
//! ```text
//! PSSUM values count total;
//! ```
//!
//! ## Arguments
//!
//! 1. `values` (VE, read): the values to add
//! 2. `count` (RE, read): how many of them, from the first, this process adds
//! 3. `total` (RE, written): the sum, the same on every process
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/pstore/pssum.rosy"))]
//! ```

use anyhow::{Error, Result};

use super::{transpile_call, variables};
use crate::{
    ast::*,
    program::{
        expressions::core::variable_identifier::VariableIdentifier,
        statements::{
            SourceLocation,
            core::variable_args::{ArgUse, infer_written},
        },
    },
    resolve::{ScopeContext, TypeResolver},
    transpile::*,
};

/// `PSSUM`: see the [module documentation](self).
#[derive(Debug)]
pub struct PssumStatement {
    /// The values to add.
    pub values: VariableIdentifier,
    /// How many of them, from the first, this process adds.
    pub count: VariableIdentifier,
    /// The sum, the same on every process.
    pub total: VariableIdentifier,
}

impl PssumStatement {
    /// Each argument, and what PSSUM does with it.
    fn args(&self) -> [(&VariableIdentifier, ArgUse); 3] {
        [
            (&self.values, ArgUse::Reads),
            (&self.count, ArgUse::Reads),
            (&self.total, ArgUse::WritesReal),
        ]
    }
}

impl FromRule for PssumStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [values, count, total] = variables(pair, Rule::pssum, "PSSUM", ["values", "count", "total"])?;
        Ok(Some(PssumStatement { values, count, total }))
    }
}

impl Transpile for PssumStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        transpile_call("PSSUM", "pssum", &self.args(), context)
    }
}

impl TranspileableStatement for PssumStatement {
    /// A variable that only PSSUM writes takes its type from here.
    fn wire_inference_edges(
        &self,
        resolver: &mut TypeResolver,
        ctx: &mut ScopeContext,
        source_location: SourceLocation,
    ) -> Option<Result<()>> {
        Some(infer_written("PSSUM", &self.args(), resolver, ctx, source_location))
    }
}
