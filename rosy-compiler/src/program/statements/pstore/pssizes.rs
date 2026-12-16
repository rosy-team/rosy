//! # PSSIZES
//!
//! The sizes a program needs for its arrays of expansions: how many multipole
//! and local expansions this process holds, copies from other processes
//! included, and how many levels the tree has.
//!
//! ## Syntax
//!
//! ```text
//! PSSIZES nmult nloc depth;
//! ```
//!
//! ## Arguments
//!
//! 1. `nmult` (RE, written): how many multipole expansions this process holds, copies included
//! 2. `nloc` (RE, written): how many local expansions it holds, copies included
//! 3. `depth` (RE, written): how many levels the tree has
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/pstore/pssizes.rosy"))]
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

/// `PSSIZES`: see the [module documentation](self).
#[derive(Debug)]
pub struct PssizesStatement {
    /// How many multipole expansions this process holds, copies included.
    pub nmult: VariableIdentifier,
    /// How many local expansions it holds, copies included.
    pub nloc: VariableIdentifier,
    /// How many levels the tree has.
    pub depth: VariableIdentifier,
}

impl PssizesStatement {
    /// Each argument, and what PSSIZES does with it.
    fn args(&self) -> [(&VariableIdentifier, ArgUse); 3] {
        [
            (&self.nmult, ArgUse::WritesReal),
            (&self.nloc, ArgUse::WritesReal),
            (&self.depth, ArgUse::WritesReal),
        ]
    }
}

impl FromRule for PssizesStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [nmult, nloc, depth] = variables(pair, Rule::pssizes, "PSSIZES", ["nmult", "nloc", "depth"])?;
        Ok(Some(PssizesStatement { nmult, nloc, depth }))
    }
}

impl Transpile for PssizesStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        transpile_call("PSSIZES", "pssizes", &self.args(), context)
    }
}

impl TranspileableStatement for PssizesStatement {
    /// A variable that only PSSIZES writes takes its type from here.
    fn wire_inference_edges(
        &self,
        resolver: &mut TypeResolver,
        ctx: &mut ScopeContext,
        source_location: SourceLocation,
    ) -> Option<Result<()>> {
        Some(infer_written("PSSIZES", &self.args(), resolver, ctx, source_location))
    }
}
