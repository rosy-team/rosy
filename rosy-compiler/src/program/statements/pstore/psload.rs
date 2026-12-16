//! # PSLOAD
//!
//! Hands this process's particles to the store: the first `count` entries of
//! each array. Particle numbers continue from the last load, lower processes
//! first: when two processes load three particles each, the first process's
//! become particles 1 to 3 and the second's 4 to 6. Call `PSBUILD` before
//! anything that needs the tree.
//!
//! ## Syntax
//!
//! ```text
//! PSLOAD x y z px py pz f n e count;
//! ```
//!
//! ## Arguments
//!
//! 1. `x` (VE, read): positions along x
//! 2. `y` (VE, read): positions along y
//! 3. `z` (VE, read): positions along z
//! 4. `px` (VE, read): momenta along x
//! 5. `py` (VE, read): momenta along y
//! 6. `pz` (VE, read): momenta along z
//! 7. `f` (VE, read): a real the store carries with each particle and never changes after PSLOAD (PHAD's `source_f`)
//! 8. `n` (VE, read): another such real (PHAD's `source_n`)
//! 9. `e` (VE, read): a tag the program owns: the store moves it with its particle and never reads it, and PSPUT may change it (PHAD keeps each particle's lattice element there)
//! 10. `count` (RE, read): how many entries of the arrays to hand over
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/pstore/psload.rosy"))]
//! ```

use anyhow::{Error, Result};

use super::{transpile_call, variables};
use crate::{
    ast::*,
    program::{
        expressions::core::variable_identifier::VariableIdentifier,
        statements::core::variable_args::ArgUse,
    },
    transpile::*,
};

/// `PSLOAD`: see the [module documentation](self).
#[derive(Debug)]
pub struct PsloadStatement {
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
    /// How many entries of the arrays to hand over.
    pub count: VariableIdentifier,
}

impl PsloadStatement {
    /// Each argument, and what PSLOAD does with it.
    fn args(&self) -> [(&VariableIdentifier, ArgUse); 10] {
        [
            (&self.x, ArgUse::Reads),
            (&self.y, ArgUse::Reads),
            (&self.z, ArgUse::Reads),
            (&self.px, ArgUse::Reads),
            (&self.py, ArgUse::Reads),
            (&self.pz, ArgUse::Reads),
            (&self.f, ArgUse::Reads),
            (&self.n, ArgUse::Reads),
            (&self.e, ArgUse::Reads),
            (&self.count, ArgUse::Reads),
        ]
    }
}

impl FromRule for PsloadStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [x, y, z, px, py, pz, f, n, e, count] = variables(pair, Rule::psload, "PSLOAD", ["x", "y", "z", "px", "py", "pz", "f", "n", "e", "count"])?;
        Ok(Some(PsloadStatement { x, y, z, px, py, pz, f, n, e, count }))
    }
}

impl Transpile for PsloadStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        transpile_call("PSLOAD", "psload", &self.args(), context)
    }
}

impl TranspileableStatement for PsloadStatement {}
