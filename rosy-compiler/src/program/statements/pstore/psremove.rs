//! # PSREMOVE
//!
//! Drops the particles whose `keep` flag is 0. Every process then holds the
//! same `removed` rows and `nremoved`. The survivors are renumbered from 1,
//! keeping their order (`old - removed numbers below it`), as a one-process
//! program's in-place compaction would number them. No particle moves between
//! processes.
//!
//! When something was removed, the store is as after `PSLOAD`: call `PSBUILD`
//! before using the tree again. That build is a first build: it balances by
//! particle count again, and `PSPREV`'s lists come from its own first pass.
//! When nothing was removed, nothing changes.
//!
//! ## Syntax
//!
//! ```text
//! PSREMOVE keep info k removed nremoved ncool;
//! ```
//!
//! ## Arguments
//!
//! 1. `keep` (VE, read): one flag per owned particle, in `PSGET` order: 0 removes it
//! 2. `info` (VE, read): `k` reals per owned particle, particle after particle, reported for the removed ones
//! 3. `k` (RE, read): how many reals per particle `info` holds; may be 0
//! 4. `removed` (VE, written): one row `old_number info(1..k)` per removed particle, from all processes, sorted by old number
//! 5. `nremoved` (RE, written): how many particles were removed, over all processes
//! 6. `ncool` (RE, read and written): the count of trailing particles (PHAD's cooling electrons); it drops by the removed numbers among them
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/pstore/psremove.rosy"))]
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

/// `PSREMOVE`: see the [module documentation](self).
#[derive(Debug)]
pub struct PsremoveStatement {
    /// One flag per owned particle, in `PSGET` order: 0 removes it.
    pub keep: VariableIdentifier,
    /// `k` reals per owned particle, particle after particle, reported for the removed ones.
    pub info: VariableIdentifier,
    /// How many reals per particle `info` holds; may be 0.
    pub k: VariableIdentifier,
    /// One row `old_number info(1..k)` per removed particle, from all processes, sorted by old number.
    pub removed: VariableIdentifier,
    /// How many particles were removed, over all processes.
    pub nremoved: VariableIdentifier,
    /// The count of trailing particles (PHAD's cooling electrons); it drops by the removed numbers among them.
    pub ncool: VariableIdentifier,
}

impl PsremoveStatement {
    /// Each argument, and what PSREMOVE does with it.
    fn args(&self) -> [(&VariableIdentifier, ArgUse); 6] {
        [
            (&self.keep, ArgUse::Reads),
            (&self.info, ArgUse::Reads),
            (&self.k, ArgUse::Reads),
            (&self.removed, ArgUse::WritesList),
            (&self.nremoved, ArgUse::WritesReal),
            (&self.ncool, ArgUse::UpdatesReal),
        ]
    }
}

impl FromRule for PsremoveStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [keep, info, k, removed, nremoved, ncool] = variables(pair, Rule::psremove, "PSREMOVE", ["keep", "info", "k", "removed", "nremoved", "ncool"])?;
        Ok(Some(PsremoveStatement { keep, info, k, removed, nremoved, ncool }))
    }
}

impl Transpile for PsremoveStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        transpile_call("PSREMOVE", "psremove", &self.args(), context)
    }
}

impl TranspileableStatement for PsremoveStatement {
    /// A variable that only PSREMOVE writes takes its type from here.
    fn wire_inference_edges(
        &self,
        resolver: &mut TypeResolver,
        ctx: &mut ScopeContext,
        source_location: SourceLocation,
    ) -> Option<Result<()>> {
        Some(infer_written("PSREMOVE", &self.args(), resolver, ctx, source_location))
    }
}
