//! # PSBUILD
//!
//! Builds the tree. Each particle's key comes from its position boosted into
//! the beam's rest frame, exactly as PHAD's `SC_A` boosts it
//! (`DOT := (WX*X+WY*Y+WZ*Z)/(RELG+1)`, `AX := X+WX*DOT`, and the same for y
//! and z). Particles then move to the process that owns their key, the leaves
//! are rebuilt from level 2 down, and each process fetches copies of the
//! particles in the boxes around its leaves (the halo). Stored positions stay
//! in the lab frame.
//!
//! The first build balances the processes by particle count and then builds
//! again by estimated work; later builds balance by measured work (see
//! `PSCOST`). Coordinates handed in by `PSTREESET` are used instead of the
//! boost, for this build only.
//!
//! ## Syntax
//!
//! ```text
//! PSBUILD q wx wy wz relg;
//! ```
//!
//! ## Arguments
//!
//! 1. `q` (RE, read): the refinement threshold: a box becomes a leaf when it and the 26 boxes around it hold at most `q` particles, as in fmmcpp
//! 2. `wx` (RE, read): the x component of the beam's common velocity, as `W = γβ`
//! 3. `wy` (RE, read): its y component
//! 4. `wz` (RE, read): its z component
//! 5. `relg` (RE, read): `γ`, as the program computed it (`sqrt(1 + W·W)`)
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/pstore/psbuild.rosy"))]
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

/// `PSBUILD`: see the [module documentation](self).
#[derive(Debug)]
pub struct PsbuildStatement {
    /// The refinement threshold: a box becomes a leaf when it and the 26 boxes around it hold at most `q` particles, as in fmmcpp.
    pub q: VariableIdentifier,
    /// The x component of the beam's common velocity, as `W = γβ`.
    pub wx: VariableIdentifier,
    /// Its y component.
    pub wy: VariableIdentifier,
    /// Its z component.
    pub wz: VariableIdentifier,
    /// `γ`, as the program computed it (`sqrt(1 + W·W)`).
    pub relg: VariableIdentifier,
}

impl PsbuildStatement {
    /// Each argument, and what PSBUILD does with it.
    fn args(&self) -> [(&VariableIdentifier, ArgUse); 5] {
        [
            (&self.q, ArgUse::Reads),
            (&self.wx, ArgUse::Reads),
            (&self.wy, ArgUse::Reads),
            (&self.wz, ArgUse::Reads),
            (&self.relg, ArgUse::Reads),
        ]
    }
}

impl FromRule for PsbuildStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [q, wx, wy, wz, relg] = variables(pair, Rule::psbuild, "PSBUILD", ["q", "wx", "wy", "wz", "relg"])?;
        Ok(Some(PsbuildStatement { q, wx, wy, wz, relg }))
    }
}

impl Transpile for PsbuildStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        transpile_call("PSBUILD", "psbuild", &self.args(), context)
    }
}

impl TranspileableStatement for PsbuildStatement {}
