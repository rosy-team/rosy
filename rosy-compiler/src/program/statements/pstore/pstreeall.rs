//! # PSTREEALL
//!
//! Every particle's tree coordinates from the last `PSBUILD` (its position
//! boosted into the rest frame, before scaling to the unit cube), in
//! particle-number order, on the first process; the others get empty arrays.
//! They stay those of the build after `PSPUT` changes the positions, which is
//! what a restart file needs (see `PSTREESET`). An error before the first
//! `PSBUILD`.
//!
//! ## Syntax
//!
//! ```text
//! PSTREEALL bx by bz count;
//! ```
//!
//! ## Arguments
//!
//! 1. `bx` (VE, written): x tree coordinates
//! 2. `by` (VE, written): y tree coordinates
//! 3. `bz` (VE, written): z tree coordinates
//! 4. `count` (RE, written): how many particles there are on the first process; 0 on the others
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/pstore/pstreeall.rosy"))]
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

/// `PSTREEALL`: see the [module documentation](self).
#[derive(Debug)]
pub struct PstreeallStatement {
    /// X tree coordinates.
    pub bx: VariableIdentifier,
    /// Y tree coordinates.
    pub by: VariableIdentifier,
    /// Z tree coordinates.
    pub bz: VariableIdentifier,
    /// How many particles there are on the first process; 0 on the others.
    pub count: VariableIdentifier,
}

impl PstreeallStatement {
    /// Each argument, and what PSTREEALL does with it.
    fn args(&self) -> [(&VariableIdentifier, ArgUse); 4] {
        [
            (&self.bx, ArgUse::WritesList),
            (&self.by, ArgUse::WritesList),
            (&self.bz, ArgUse::WritesList),
            (&self.count, ArgUse::WritesReal),
        ]
    }
}

impl FromRule for PstreeallStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [bx, by, bz, count] = variables(pair, Rule::pstreeall, "PSTREEALL", ["bx", "by", "bz", "count"])?;
        Ok(Some(PstreeallStatement { bx, by, bz, count }))
    }
}

impl Transpile for PstreeallStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        transpile_call("PSTREEALL", "pstreeall", &self.args(), context)
    }
}

impl TranspileableStatement for PstreeallStatement {
    /// A variable that only PSTREEALL writes takes its type from here.
    fn wire_inference_edges(
        &self,
        resolver: &mut TypeResolver,
        ctx: &mut ScopeContext,
        source_location: SourceLocation,
    ) -> Option<Result<()>> {
        Some(infer_written("PSTREEALL", &self.args(), resolver, ctx, source_location))
    }
}
