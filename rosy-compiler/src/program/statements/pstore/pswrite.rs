//! # PSWRITE
//!
//! Writes the first `count` strings of every process's `lines` to file `unit`,
//! lower processes first, one string per line, in one write by the first
//! process. With `PSSLICE`, the processes format their parts of a file in
//! parallel and it comes out in particle order.
//!
//! ## Syntax
//!
//! ```text
//! PSWRITE unit lines count;
//! ```
//!
//! ## Arguments
//!
//! 1. `unit` (RE, read): the file unit; only the first process needs it open
//! 2. `lines` (array of strings, read): the lines to write
//! 3. `count` (RE, read): how many of `lines`, from the first, this process writes
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/pstore/pswrite.rosy"))]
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

/// `PSWRITE`: see the [module documentation](self).
#[derive(Debug)]
pub struct PswriteStatement {
    /// The file unit; only the first process needs it open.
    pub unit: VariableIdentifier,
    /// The lines to write.
    pub lines: VariableIdentifier,
    /// How many of `lines`, from the first, this process writes.
    pub count: VariableIdentifier,
}

impl PswriteStatement {
    /// Each argument, and what PSWRITE does with it.
    fn args(&self) -> [(&VariableIdentifier, ArgUse); 3] {
        [
            (&self.unit, ArgUse::Reads),
            (&self.lines, ArgUse::Reads),
            (&self.count, ArgUse::Reads),
        ]
    }
}

impl FromRule for PswriteStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [unit, lines, count] = variables(pair, Rule::pswrite, "PSWRITE", ["unit", "lines", "count"])?;
        Ok(Some(PswriteStatement { unit, lines, count }))
    }
}

impl Transpile for PswriteStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        transpile_call("PSWRITE", "pswrite", &self.args(), context)
    }
}

impl TranspileableStatement for PswriteStatement {}
