//! # PSDOWN
//!
//! The downward pass's work at one level on this process: which local
//! expansions to form, and from what. Each record is
//! `index cx cy cz parent_index pcx pcy pcz` (the local expansion's position
//! and its box's centre, then its parent's, with parent index 0 at level 2),
//! then `n (multipole_index cx cy cz)...`, the multipole expansions to
//! convert. Positions and indices count from 1. See `rosy_lib`'s
//! `ParticleStore::downward_list`.
//!
//! Also starts the clock that the next `PSMSYNC` or `PSLSYNC` stops, so the
//! store can balance processes by the time this work takes.
//!
//! ## Syntax
//!
//! ```text
//! PSDOWN level list count;
//! ```
//!
//! ## Arguments
//!
//! 1. `level` (RE, read): the tree level
//! 2. `list` (VE, written): the work list: one record per box this process owns at that level
//! 3. `count` (RE, written): how many records `list` holds
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/pstore/psdown.rosy"))]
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

/// `PSDOWN`: see the [module documentation](self).
#[derive(Debug)]
pub struct PsdownStatement {
    /// The tree level.
    pub level: VariableIdentifier,
    /// The work list: one record per box this process owns at that level.
    pub list: VariableIdentifier,
    /// How many records `list` holds.
    pub count: VariableIdentifier,
}

impl PsdownStatement {
    /// Each argument, and what PSDOWN does with it.
    fn args(&self) -> [(&VariableIdentifier, ArgUse); 3] {
        [
            (&self.level, ArgUse::Reads),
            (&self.list, ArgUse::WritesList),
            (&self.count, ArgUse::WritesReal),
        ]
    }
}

impl FromRule for PsdownStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [level, list, count] = variables(pair, Rule::psdown, "PSDOWN", ["level", "list", "count"])?;
        Ok(Some(PsdownStatement { level, list, count }))
    }
}

impl Transpile for PsdownStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        transpile_call("PSDOWN", "psdown", &self.args(), context)
    }
}

impl TranspileableStatement for PsdownStatement {
    /// A variable that only PSDOWN writes takes its type from here.
    fn wire_inference_edges(
        &self,
        resolver: &mut TypeResolver,
        ctx: &mut ScopeContext,
        source_location: SourceLocation,
    ) -> Option<Result<()>> {
        Some(infer_written("PSDOWN", &self.args(), resolver, ctx, source_location))
    }
}
