//! # PSFMMPROCS
//!
//! For each of this process's leaves, the process fmmcpp would deal it to
//! among `nprocs`, with or without its load balancing: leaves deepest first by
//! box number, each costing the sources around it times its own, sorted as
//! fmmcpp sorts them. For programs that report per-process results the way
//! the file-based code did.
//!
//! ## Syntax
//!
//! ```text
//! PSFMMPROCS nprocs balance procs;
//! ```
//!
//! ## Arguments
//!
//! 1. `nprocs` (RE, read): how many processes fmmcpp would deal among; a whole number, at least 1
//! 2. `balance` (RE, read): greater than 0 for fmmcpp's load balancing
//! 3. `procs` (VE, written): for each owned leaf, in `PSLISTS` order, its process, from 1
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/pstore/psfmmprocs.rosy"))]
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

/// `PSFMMPROCS`: see the [module documentation](self).
#[derive(Debug)]
pub struct PsfmmprocsStatement {
    /// How many processes fmmcpp would deal among; a whole number, at least 1.
    pub nprocs: VariableIdentifier,
    /// Greater than 0 for fmmcpp's load balancing.
    pub balance: VariableIdentifier,
    /// For each owned leaf, in `PSLISTS` order, its process, from 1.
    pub procs: VariableIdentifier,
}

impl PsfmmprocsStatement {
    /// Each argument, and what PSFMMPROCS does with it.
    fn args(&self) -> [(&VariableIdentifier, ArgUse); 3] {
        [
            (&self.nprocs, ArgUse::Reads),
            (&self.balance, ArgUse::Reads),
            (&self.procs, ArgUse::WritesList),
        ]
    }
}

impl FromRule for PsfmmprocsStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [nprocs, balance, procs] = variables(pair, Rule::psfmmprocs, "PSFMMPROCS", ["nprocs", "balance", "procs"])?;
        Ok(Some(PsfmmprocsStatement { nprocs, balance, procs }))
    }
}

impl Transpile for PsfmmprocsStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        transpile_call("PSFMMPROCS", "psfmmprocs", &self.args(), context)
    }
}

impl TranspileableStatement for PsfmmprocsStatement {
    /// A variable that only PSFMMPROCS writes takes its type from here.
    fn wire_inference_edges(
        &self,
        resolver: &mut TypeResolver,
        ctx: &mut ScopeContext,
        source_location: SourceLocation,
    ) -> Option<Result<()>> {
        Some(infer_written("PSFMMPROCS", &self.args(), resolver, ctx, source_location))
    }
}
