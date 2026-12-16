//! # PSPUT
//!
//! Writes this process's own particles back into the store: the first `nown`
//! entries of each array, in `PSGET` order (`nown` as `PSGET` gave it).
//! `f` and `n` never change after `PSLOAD`, so they are not passed. Other
//! processes' copies keep the old values until `PSHALO`.
//!
//! ## Syntax
//!
//! ```text
//! PSPUT x y z px py pz e;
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
//! 7. `e` (VE, read): each particle's tag (see `PSLOAD`)
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/pstore/psput.rosy"))]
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

/// `PSPUT`: see the [module documentation](self).
#[derive(Debug)]
pub struct PsputStatement {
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
    /// Each particle's tag (see `PSLOAD`).
    pub e: VariableIdentifier,
}

impl PsputStatement {
    /// Each argument, and what PSPUT does with it.
    fn args(&self) -> [(&VariableIdentifier, ArgUse); 7] {
        [
            (&self.x, ArgUse::Reads),
            (&self.y, ArgUse::Reads),
            (&self.z, ArgUse::Reads),
            (&self.px, ArgUse::Reads),
            (&self.py, ArgUse::Reads),
            (&self.pz, ArgUse::Reads),
            (&self.e, ArgUse::Reads),
        ]
    }
}

impl FromRule for PsputStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [x, y, z, px, py, pz, e] = variables(pair, Rule::psput, "PSPUT", ["x", "y", "z", "px", "py", "pz", "e"])?;
        Ok(Some(PsputStatement { x, y, z, px, py, pz, e }))
    }
}

impl Transpile for PsputStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        transpile_call("PSPUT", "psput", &self.args(), context)
    }
}

impl TranspileableStatement for PsputStatement {}
