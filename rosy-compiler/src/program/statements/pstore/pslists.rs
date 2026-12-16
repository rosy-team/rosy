//! # PSLISTS
//!
//! For each of this process's leaves, which entries of the `PSGET` arrays sit
//! in the leaf, which sit in the boxes around it, and where the leaf's centre
//! is. Leaf `i`'s own particles are `snumbs(start_snumbs(i))` to
//! `snumbs(start_snumbs(i+1)-1)`, and its neighbours likewise in `nnumbs`.
//! These are the lists fmmcpp used to write to a file.
//!
//! ## Syntax
//!
//! ```text
//! PSLISTS snumbs start_snumbs nnumbs start_nnumbs cx cy cz nleaves;
//! ```
//!
//! ## Arguments
//!
//! 1. `snumbs` (VE, written): the positions (from 1, in the `PSGET` arrays) of each leaf's own particles, in particle-number order, leaf after leaf
//! 2. `start_snumbs` (VE, written): where each leaf's run in `snumbs` starts, with one more entry past the last run
//! 3. `nnumbs` (VE, written): the positions of the particles in the boxes around each leaf (the leaf itself left out), box by box in fmmcpp's order, each box in particle-number order, leaf after leaf
//! 4. `start_nnumbs` (VE, written): where each leaf's run in `nnumbs` starts, with one more entry past the last run
//! 5. `cx` (VE, written): the x coordinate of each leaf's centre, in the unit cube the tree was built in
//! 6. `cy` (VE, written): the y coordinate of each centre
//! 7. `cz` (VE, written): the z coordinate of each centre
//! 8. `nleaves` (RE, written): how many leaves this process owns
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/pstore/pslists.rosy"))]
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

/// `PSLISTS`: see the [module documentation](self).
#[derive(Debug)]
pub struct PslistsStatement {
    /// The positions (from 1, in the `PSGET` arrays) of each leaf's own particles, in particle-number order, leaf after leaf.
    pub snumbs: VariableIdentifier,
    /// Where each leaf's run in `snumbs` starts, with one more entry past the last run.
    pub start_snumbs: VariableIdentifier,
    /// The positions of the particles in the boxes around each leaf (the leaf itself left out), box by box in fmmcpp's order, each box in particle-number order, leaf after leaf.
    pub nnumbs: VariableIdentifier,
    /// Where each leaf's run in `nnumbs` starts, with one more entry past the last run.
    pub start_nnumbs: VariableIdentifier,
    /// The x coordinate of each leaf's centre, in the unit cube the tree was built in.
    pub cx: VariableIdentifier,
    /// The y coordinate of each centre.
    pub cy: VariableIdentifier,
    /// The z coordinate of each centre.
    pub cz: VariableIdentifier,
    /// How many leaves this process owns.
    pub nleaves: VariableIdentifier,
}

impl PslistsStatement {
    /// Each argument, and what PSLISTS does with it.
    fn args(&self) -> [(&VariableIdentifier, ArgUse); 8] {
        [
            (&self.snumbs, ArgUse::WritesList),
            (&self.start_snumbs, ArgUse::WritesList),
            (&self.nnumbs, ArgUse::WritesList),
            (&self.start_nnumbs, ArgUse::WritesList),
            (&self.cx, ArgUse::WritesList),
            (&self.cy, ArgUse::WritesList),
            (&self.cz, ArgUse::WritesList),
            (&self.nleaves, ArgUse::WritesReal),
        ]
    }
}

impl FromRule for PslistsStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [snumbs, start_snumbs, nnumbs, start_nnumbs, cx, cy, cz, nleaves] = variables(pair, Rule::pslists, "PSLISTS", ["snumbs", "start_snumbs", "nnumbs", "start_nnumbs", "cx", "cy", "cz", "nleaves"])?;
        Ok(Some(PslistsStatement { snumbs, start_snumbs, nnumbs, start_nnumbs, cx, cy, cz, nleaves }))
    }
}

impl Transpile for PslistsStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        transpile_call("PSLISTS", "pslists", &self.args(), context)
    }
}

impl TranspileableStatement for PslistsStatement {
    /// A variable that only PSLISTS writes takes its type from here.
    fn wire_inference_edges(
        &self,
        resolver: &mut TypeResolver,
        ctx: &mut ScopeContext,
        source_location: SourceLocation,
    ) -> Option<Result<()>> {
        Some(infer_written("PSLISTS", &self.args(), resolver, ctx, source_location))
    }
}
