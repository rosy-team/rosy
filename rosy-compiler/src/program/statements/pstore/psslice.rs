//! # PSSLICE
//!
//! This process's share of the particles, in particle-number order: numbers
//! `first` to `first+count-1`, process r getting the r-th of as many equal
//! runs as there are processes. Lets every process format its own part of an
//! output file, which `PSWRITE` then writes in order.
//!
//! ## Syntax
//!
//! ```text
//! PSSLICE x y z px py pz f n e first count;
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
//! 10. `first` (RE, written): the number of this process's first particle
//! 11. `count` (RE, written): how many particles this process gets
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/pstore/psslice.rosy"))]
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

/// `PSSLICE`: see the [module documentation](self).
#[derive(Debug)]
pub struct PssliceStatement {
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
    /// The number of this process's first particle.
    pub first: VariableIdentifier,
    /// How many particles this process gets.
    pub count: VariableIdentifier,
}

impl PssliceStatement {
    /// Each argument, and what PSSLICE does with it.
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
            (&self.first, ArgUse::WritesReal),
            (&self.count, ArgUse::WritesReal),
        ]
    }
}

impl FromRule for PssliceStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [x, y, z, px, py, pz, f, n, e, first, count] = variables(pair, Rule::psslice, "PSSLICE", ["x", "y", "z", "px", "py", "pz", "f", "n", "e", "first", "count"])?;
        Ok(Some(PssliceStatement { x, y, z, px, py, pz, f, n, e, first, count }))
    }
}

impl Transpile for PssliceStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        transpile_call("PSSLICE", "psslice", &self.args(), context)
    }
}

impl TranspileableStatement for PssliceStatement {
    /// A variable that only PSSLICE writes takes its type from here.
    fn wire_inference_edges(
        &self,
        resolver: &mut TypeResolver,
        ctx: &mut ScopeContext,
        source_location: SourceLocation,
    ) -> Option<Result<()>> {
        Some(infer_written("PSSLICE", &self.args(), resolver, ctx, source_location))
    }
}
