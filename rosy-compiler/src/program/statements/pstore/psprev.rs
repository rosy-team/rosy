//! # PSPREV
//!
//! For each of this process's own particles, in `PSGET` order, the particle
//! numbers (from 1, ascending) that were in its leaf's neighbourhood (the leaf
//! and the boxes around it) before the last `PSBUILD`. `PSGET` includes copies
//! of all of these particles, and `PSPOS` finds them.
//!
//! The first `PSBUILD`, and the first after `PSREMOVE`, builds the tree twice
//! (see `PSBUILD`), so after it the lists are already filled: each holds the
//! neighbourhood from that build's first pass.
//!
//! ## Syntax
//!
//! ```text
//! PSPREV ids start;
//! ```
//!
//! ## Arguments
//!
//! 1. `ids` (VE, written): every particle's list, one after another
//! 2. `start` (VE, written): where each particle's list starts in `ids`, with one more entry past the last list
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/pstore/psprev.rosy"))]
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

/// `PSPREV`: see the [module documentation](self).
#[derive(Debug)]
pub struct PsprevStatement {
    /// Every particle's list, one after another.
    pub ids: VariableIdentifier,
    /// Where each particle's list starts in `ids`, with one more entry past the last list.
    pub start: VariableIdentifier,
}

impl PsprevStatement {
    /// Each argument, and what PSPREV does with it.
    fn args(&self) -> [(&VariableIdentifier, ArgUse); 2] {
        [
            (&self.ids, ArgUse::WritesList),
            (&self.start, ArgUse::WritesList),
        ]
    }
}

impl FromRule for PsprevStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [ids, start] = variables(pair, Rule::psprev, "PSPREV", ["ids", "start"])?;
        Ok(Some(PsprevStatement { ids, start }))
    }
}

impl Transpile for PsprevStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        transpile_call("PSPREV", "psprev", &self.args(), context)
    }
}

impl TranspileableStatement for PsprevStatement {
    /// A variable that only PSPREV writes takes its type from here.
    fn wire_inference_edges(
        &self,
        resolver: &mut TypeResolver,
        ctx: &mut ScopeContext,
        source_location: SourceLocation,
    ) -> Option<Result<()>> {
        Some(infer_written("PSPREV", &self.args(), resolver, ctx, source_location))
    }
}
