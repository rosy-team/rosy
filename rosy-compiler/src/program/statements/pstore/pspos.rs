//! # PSPOS
//!
//! Where each particle number sits in the `PSGET` arrays: its position from 1,
//! or 0 when this process holds no copy of it.
//!
//! ## Syntax
//!
//! ```text
//! PSPOS ids positions;
//! ```
//!
//! ## Arguments
//!
//! 1. `ids` (VE, read): particle numbers, from 1
//! 2. `positions` (VE, written): for each, its position in the `PSGET` arrays, from 1, or 0
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/pstore/pspos.rosy"))]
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

/// `PSPOS`: see the [module documentation](self).
#[derive(Debug)]
pub struct PsposStatement {
    /// Particle numbers, from 1.
    pub ids: VariableIdentifier,
    /// For each, its position in the `PSGET` arrays, from 1, or 0.
    pub positions: VariableIdentifier,
}

impl PsposStatement {
    /// Each argument, and what PSPOS does with it.
    fn args(&self) -> [(&VariableIdentifier, ArgUse); 2] {
        [
            (&self.ids, ArgUse::Reads),
            (&self.positions, ArgUse::WritesList),
        ]
    }
}

impl FromRule for PsposStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [ids, positions] = variables(pair, Rule::pspos, "PSPOS", ["ids", "positions"])?;
        Ok(Some(PsposStatement { ids, positions }))
    }
}

impl Transpile for PsposStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        transpile_call("PSPOS", "pspos", &self.args(), context)
    }
}

impl TranspileableStatement for PsposStatement {
    /// A variable that only PSPOS writes takes its type from here.
    fn wire_inference_edges(
        &self,
        resolver: &mut TypeResolver,
        ctx: &mut ScopeContext,
        source_location: SourceLocation,
    ) -> Option<Result<()>> {
        Some(infer_written("PSPOS", &self.args(), resolver, ctx, source_location))
    }
}
