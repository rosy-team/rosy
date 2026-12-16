//! # PSUP
//!
//! The upward pass's work at one level on this process: which multipole
//! expansions to form, and from what. Each record is `index cx cy cz kind`
//! (the expansion's position and its box's centre); kind 0 then gives
//! `n position...`, the particles to sum; kind 1 gives
//! `nc (child_index cx cy cz)...`, the children's expansions to shift, then
//! `nd (n position...)...`, particles to sum about this box's centre.
//! Positions and indices count from 1. See `rosy_lib`'s
//! `ParticleStore::upward_list`.
//!
//! Also starts the clock that the next `PSMSYNC` or `PSLSYNC` stops, so the
//! store can balance processes by the time this work takes.
//!
//! ## Syntax
//!
//! ```text
//! PSUP level list count;
//! ```
//!
//! ## Arguments
//!
//! 1. `level` (RE, read): the tree level
//! 2. `list` (VE, written): the work list: one record per multipole expansion this process owns at that level
//! 3. `count` (RE, written): how many records `list` holds
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/pstore/psup.rosy"))]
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

/// `PSUP`: see the [module documentation](self).
#[derive(Debug)]
pub struct PsupStatement {
    /// The tree level.
    pub level: VariableIdentifier,
    /// The work list: one record per multipole expansion this process owns at that level.
    pub list: VariableIdentifier,
    /// How many records `list` holds.
    pub count: VariableIdentifier,
}

impl PsupStatement {
    /// Each argument, and what PSUP does with it.
    fn args(&self) -> [(&VariableIdentifier, ArgUse); 3] {
        [
            (&self.level, ArgUse::Reads),
            (&self.list, ArgUse::WritesList),
            (&self.count, ArgUse::WritesReal),
        ]
    }
}

impl FromRule for PsupStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [level, list, count] = variables(pair, Rule::psup, "PSUP", ["level", "list", "count"])?;
        Ok(Some(PsupStatement { level, list, count }))
    }
}

impl Transpile for PsupStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        transpile_call("PSUP", "psup", &self.args(), context)
    }
}

impl TranspileableStatement for PsupStatement {
    /// A variable that only PSUP writes takes its type from here.
    fn wire_inference_edges(
        &self,
        resolver: &mut TypeResolver,
        ctx: &mut ScopeContext,
        source_location: SourceLocation,
    ) -> Option<Result<()>> {
        Some(infer_written("PSUP", &self.args(), resolver, ctx, source_location))
    }
}
