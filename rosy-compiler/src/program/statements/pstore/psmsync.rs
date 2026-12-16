//! # PSMSYNC
//!
//! Exchanges one level's multipole expansions: each process sends the
//! expansions of the boxes it owns to the processes that need copies, and
//! stores the copies it receives in `cells`. Call it after the level's `PSUP`
//! work.
//!
//! ## Syntax
//!
//! ```text
//! PSMSYNC cells level;
//! ```
//!
//! ## Arguments
//!
//! 1. `cells` (array of cells, read and written): the program's multipole expansions, one cell each, at the positions `PSUP` and `PSDOWN` give
//! 2. `level` (RE, read): the tree level to exchange
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/pstore/psmsync.fox"))]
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

/// `PSMSYNC`: see the [module documentation](self).
#[derive(Debug)]
pub struct PsmsyncStatement {
    /// The program's multipole expansions, one cell each, at the positions `PSUP` and `PSDOWN` give.
    pub cells: VariableIdentifier,
    /// The tree level to exchange.
    pub level: VariableIdentifier,
}

impl PsmsyncStatement {
    /// Each argument, and what PSMSYNC does with it.
    fn args(&self) -> [(&VariableIdentifier, ArgUse); 2] {
        [
            (&self.cells, ArgUse::Cells),
            (&self.level, ArgUse::Reads),
        ]
    }
}

impl FromRule for PsmsyncStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [cells, level] = variables(pair, Rule::psmsync, "PSMSYNC", ["cells", "level"])?;
        Ok(Some(PsmsyncStatement { cells, level }))
    }
}

impl Transpile for PsmsyncStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        transpile_call("PSMSYNC", "psmsync", &self.args(), context)
    }
}

impl TranspileableStatement for PsmsyncStatement {
    /// A variable that only PSMSYNC writes takes its type from here.
    fn wire_inference_edges(
        &self,
        resolver: &mut TypeResolver,
        ctx: &mut ScopeContext,
        source_location: SourceLocation,
    ) -> Option<Result<()>> {
        Some(infer_written("PSMSYNC", &self.args(), resolver, ctx, source_location))
    }
}
