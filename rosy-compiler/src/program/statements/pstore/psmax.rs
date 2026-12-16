//! # PSMAX
//!
//! The largest of each process's first `count` values, over all processes.
//! Exact, so it does not depend on the number of processes. `count` must be at
//! least 1 on every process.
//!
//! ## Syntax
//!
//! ```text
//! PSMAX values count max;
//! ```
//!
//! ## Arguments
//!
//! 1. `values` (VE, read): the values
//! 2. `count` (RE, read): how many of them, from the first, this process contributes; at least 1
//! 3. `max` (RE, written): the largest, the same on every process
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/pstore/psmax.rosy"))]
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

/// `PSMAX`: see the [module documentation](self).
#[derive(Debug)]
pub struct PsmaxStatement {
    /// The values.
    pub values: VariableIdentifier,
    /// How many of them, from the first, this process contributes; at least 1.
    pub count: VariableIdentifier,
    /// The largest, the same on every process.
    pub max: VariableIdentifier,
}

impl PsmaxStatement {
    /// Each argument, and what PSMAX does with it.
    fn args(&self) -> [(&VariableIdentifier, ArgUse); 3] {
        [
            (&self.values, ArgUse::Reads),
            (&self.count, ArgUse::Reads),
            (&self.max, ArgUse::WritesReal),
        ]
    }
}

impl FromRule for PsmaxStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [values, count, max] = variables(pair, Rule::psmax, "PSMAX", ["values", "count", "max"])?;
        Ok(Some(PsmaxStatement { values, count, max }))
    }
}

impl Transpile for PsmaxStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        transpile_call("PSMAX", "psmax", &self.args(), context)
    }
}

impl TranspileableStatement for PsmaxStatement {
    /// A variable that only PSMAX writes takes its type from here.
    fn wire_inference_edges(
        &self,
        resolver: &mut TypeResolver,
        ctx: &mut ScopeContext,
        source_location: SourceLocation,
    ) -> Option<Result<()>> {
        Some(infer_written("PSMAX", &self.args(), resolver, ctx, source_location))
    }
}
