//! # PSSUMSEQ
//!
//! The sum of one value per particle in particle-number order, starting from
//! +0, exactly as a one-process loop adds them, on every process. Each process
//! adds one run of particle numbers onto the total passed on by the process
//! before it, so memory per process stays its own share.
//!
//! ## Syntax
//!
//! ```text
//! PSSUMSEQ values count total;
//! ```
//!
//! ## Arguments
//!
//! 1. `values` (VE, read): one value per owned particle, in `PSGET` order
//! 2. `count` (RE, read): how many values: must be the number of owned particles
//! 3. `total` (RE, written): the sum, the same on every process
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/pstore/pssumseq.rosy"))]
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

/// `PSSUMSEQ`: see the [module documentation](self).
#[derive(Debug)]
pub struct PssumseqStatement {
    /// One value per owned particle, in `PSGET` order.
    pub values: VariableIdentifier,
    /// How many values: must be the number of owned particles.
    pub count: VariableIdentifier,
    /// The sum, the same on every process.
    pub total: VariableIdentifier,
}

impl PssumseqStatement {
    /// Each argument, and what PSSUMSEQ does with it.
    fn args(&self) -> [(&VariableIdentifier, ArgUse); 3] {
        [
            (&self.values, ArgUse::Reads),
            (&self.count, ArgUse::Reads),
            (&self.total, ArgUse::WritesReal),
        ]
    }
}

impl FromRule for PssumseqStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [values, count, total] = variables(pair, Rule::pssumseq, "PSSUMSEQ", ["values", "count", "total"])?;
        Ok(Some(PssumseqStatement { values, count, total }))
    }
}

impl Transpile for PssumseqStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        transpile_call("PSSUMSEQ", "pssumseq", &self.args(), context)
    }
}

impl TranspileableStatement for PssumseqStatement {
    /// A variable that only PSSUMSEQ writes takes its type from here.
    fn wire_inference_edges(
        &self,
        resolver: &mut TypeResolver,
        ctx: &mut ScopeContext,
        source_location: SourceLocation,
    ) -> Option<Result<()>> {
        Some(infer_written("PSSUMSEQ", &self.args(), resolver, ctx, source_location))
    }
}
