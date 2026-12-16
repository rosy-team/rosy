//! # PSALL
//!
//! Every particle, in particle-number order, on the first process; the other
//! processes get empty arrays. For output: it gathers everything on one
//! process, so `PSSLICE` and `PSWRITE` scale better for large runs.
//!
//! ## Syntax
//!
//! ```text
//! PSALL x y z px py pz f n e count;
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
//! 10. `count` (RE, written): how many particles there are on the first process; 0 on the others
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/pstore/psall.rosy"))]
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

/// `PSALL`: see the [module documentation](self).
#[derive(Debug)]
pub struct PsallStatement {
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
    /// How many particles there are on the first process; 0 on the others.
    pub count: VariableIdentifier,
}

impl PsallStatement {
    /// Each argument, and what PSALL does with it.
    fn args(&self) -> [(&VariableIdentifier, ArgUse); 10] {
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
            (&self.count, ArgUse::WritesReal),
        ]
    }
}

impl FromRule for PsallStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [x, y, z, px, py, pz, f, n, e, count] = variables(pair, Rule::psall, "PSALL", ["x", "y", "z", "px", "py", "pz", "f", "n", "e", "count"])?;
        Ok(Some(PsallStatement { x, y, z, px, py, pz, f, n, e, count }))
    }
}

impl Transpile for PsallStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        transpile_call("PSALL", "psall", &self.args(), context)
    }
}

impl TranspileableStatement for PsallStatement {
    /// A variable that only PSALL writes takes its type from here.
    fn wire_inference_edges(
        &self,
        resolver: &mut TypeResolver,
        ctx: &mut ScopeContext,
        source_location: SourceLocation,
    ) -> Option<Result<()>> {
        Some(infer_written("PSALL", &self.args(), resolver, ctx, source_location))
    }
}
