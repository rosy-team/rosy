//! # PSCOST
//!
//! Charges measured work to one of this process's leaves. The next `PSBUILD`
//! balances the processes by these costs plus the time each process spent
//! between `PSUP` or `PSDOWN` and the next sync. A program that never calls it
//! is balanced by an estimate.
//!
//! Unlike the other statements, it only touches the calling process: the
//! processes need not call it the same number of times.
//!
//! ## Syntax
//!
//! ```text
//! PSCOST leaf seconds;
//! ```
//!
//! ## Arguments
//!
//! 1. `leaf` (RE, read): the leaf's position in `PSLISTS` order, from 1
//! 2. `seconds` (RE, read): the work, in seconds; a negative value counts as 0
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/pstore/pscost.rosy"))]
//! ```

use anyhow::{Error, Result};

use super::{transpile_call, variables};
use crate::{
    ast::*,
    program::{
        expressions::core::variable_identifier::VariableIdentifier,
        statements::core::variable_args::ArgUse,
    },
    transpile::*,
};

/// `PSCOST`: see the [module documentation](self).
#[derive(Debug)]
pub struct PscostStatement {
    /// The leaf's position in `PSLISTS` order, from 1.
    pub leaf: VariableIdentifier,
    /// The work, in seconds; a negative value counts as 0.
    pub seconds: VariableIdentifier,
}

impl PscostStatement {
    /// Each argument, and what PSCOST does with it.
    fn args(&self) -> [(&VariableIdentifier, ArgUse); 2] {
        [
            (&self.leaf, ArgUse::Reads),
            (&self.seconds, ArgUse::Reads),
        ]
    }
}

impl FromRule for PscostStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [leaf, seconds] = variables(pair, Rule::pscost, "PSCOST", ["leaf", "seconds"])?;
        Ok(Some(PscostStatement { leaf, seconds }))
    }
}

impl Transpile for PscostStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        transpile_call("PSCOST", "pscost", &self.args(), context)
    }
}

impl TranspileableStatement for PscostStatement {}
