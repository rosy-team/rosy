//! # PSLSYNC
//!
//! Exchanges one level's local expansions: each process sends the expansions
//! of the boxes it owns to the processes that need copies, and stores the
//! copies it receives in `cells`. Call it after the level's `PSDOWN` work.
//!
//! ## Syntax
//!
//! ```text
//! PSLSYNC cells level;
//! ```
//!
//! ## Arguments
//!
//! 1. `cells` (array of cells, read and written): the program's local expansions, one cell each, at the positions `PSDOWN` and `PSLEAFLOC` give
//! 2. `level` (RE, read): the tree level to exchange
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/pstore/pslsync.fox"))]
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

/// `PSLSYNC`: see the [module documentation](self).
#[derive(Debug)]
pub struct PslsyncStatement {
    /// The program's local expansions, one cell each, at the positions `PSDOWN` and `PSLEAFLOC` give.
    pub cells: VariableIdentifier,
    /// The tree level to exchange.
    pub level: VariableIdentifier,
}

impl PslsyncStatement {
    /// Each argument, and what PSLSYNC does with it.
    fn args(&self) -> [(&VariableIdentifier, ArgUse); 2] {
        [
            (&self.cells, ArgUse::Cells),
            (&self.level, ArgUse::Reads),
        ]
    }
}

impl FromRule for PslsyncStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [cells, level] = variables(pair, Rule::pslsync, "PSLSYNC", ["cells", "level"])?;
        Ok(Some(PslsyncStatement { cells, level }))
    }
}

impl Transpile for PslsyncStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        transpile_call("PSLSYNC", "pslsync", &self.args(), context)
    }
}

impl TranspileableStatement for PslsyncStatement {
    /// A variable that only PSLSYNC writes takes its type from here.
    fn wire_inference_edges(
        &self,
        resolver: &mut TypeResolver,
        ctx: &mut ScopeContext,
        source_location: SourceLocation,
    ) -> Option<Result<()>> {
        Some(infer_written("PSLSYNC", &self.args(), resolver, ctx, source_location))
    }
}
