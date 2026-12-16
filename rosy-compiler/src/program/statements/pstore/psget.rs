//! # PSGET
//!
//! Fills the arrays with this process's own particles, then its copies of
//! other processes' particles: first those in the boxes around its leaves (the
//! halo), then those that were near its particles before the last `PSBUILD`
//! (the ones `PSPREV` names) and are in neither. Positions in these arrays are
//! what `PSLISTS`, `PSPOS` and `PSPREV` point into, and `PSPUT` writes the
//! first `nown` entries back.
//!
//! ## Syntax
//!
//! ```text
//! PSGET x y z px py pz f n e ids nown;
//! ```
//!
//! ## Arguments
//!
//! 1. `x` (VE, written): positions along x
//! 2. `y` (VE, written): positions along y
//! 3. `z` (VE, written): positions along z
//! 4. `px` (VE, written): momenta along x
//! 5. `py` (VE, written): momenta along y
//! 6. `pz` (VE, written): momenta along z
//! 7. `f` (VE, written): a real the store carries with each particle and never changes after PSLOAD (PHAD's `source_f`)
//! 8. `n` (VE, written): another such real (PHAD's `source_n`)
//! 9. `e` (VE, written): a tag the program owns: the store moves it with its particle and never reads it, and PSPUT may change it (PHAD keeps each particle's lattice element there)
//! 10. `ids` (VE, written): each entry's particle number, from 1
//! 11. `nown` (RE, written): how many entries, from the first, are this process's own particles
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/pstore/psget.rosy"))]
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

/// `PSGET`: see the [module documentation](self).
#[derive(Debug)]
pub struct PsgetStatement {
    /// Positions along x.
    pub x: VariableIdentifier,
    /// Positions along y.
    pub y: VariableIdentifier,
    /// Positions along z.
    pub z: VariableIdentifier,
    /// Momenta along x.
    pub px: VariableIdentifier,
    /// Momenta along y.
    pub py: VariableIdentifier,
    /// Momenta along z.
    pub pz: VariableIdentifier,
    /// A real the store carries with each particle and never changes after PSLOAD (PHAD's `source_f`).
    pub f: VariableIdentifier,
    /// Another such real (PHAD's `source_n`).
    pub n: VariableIdentifier,
    /// A tag the program owns: the store moves it with its particle and never reads it, and PSPUT may change it (PHAD keeps each particle's lattice element there).
    pub e: VariableIdentifier,
    /// Each entry's particle number, from 1.
    pub ids: VariableIdentifier,
    /// How many entries, from the first, are this process's own particles.
    pub nown: VariableIdentifier,
}

impl PsgetStatement {
    /// Each argument, and what PSGET does with it.
    fn args(&self) -> [(&VariableIdentifier, ArgUse); 11] {
        [
            (&self.x, ArgUse::WritesList),
            (&self.y, ArgUse::WritesList),
            (&self.z, ArgUse::WritesList),
            (&self.px, ArgUse::WritesList),
            (&self.py, ArgUse::WritesList),
            (&self.pz, ArgUse::WritesList),
            (&self.f, ArgUse::WritesList),
            (&self.n, ArgUse::WritesList),
            (&self.e, ArgUse::WritesList),
            (&self.ids, ArgUse::WritesList),
            (&self.nown, ArgUse::WritesReal),
        ]
    }
}

impl FromRule for PsgetStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [x, y, z, px, py, pz, f, n, e, ids, nown] = variables(pair, Rule::psget, "PSGET", ["x", "y", "z", "px", "py", "pz", "f", "n", "e", "ids", "nown"])?;
        Ok(Some(PsgetStatement { x, y, z, px, py, pz, f, n, e, ids, nown }))
    }
}

impl Transpile for PsgetStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        transpile_call("PSGET", "psget", &self.args(), context)
    }
}

impl TranspileableStatement for PsgetStatement {
    /// A variable that only PSGET writes takes its type from here.
    fn wire_inference_edges(
        &self,
        resolver: &mut TypeResolver,
        ctx: &mut ScopeContext,
        source_location: SourceLocation,
    ) -> Option<Result<()>> {
        Some(infer_written("PSGET", &self.args(), resolver, ctx, source_location))
    }
}
