//! # PSLEAFLOC
//!
//! For each of this process's leaves, in `PSLISTS` order, the position of its
//! local expansion in the program's array of local expansions (the array
//! `PSLSYNC` exchanges).
//!
//! ## Syntax
//!
//! ```text
//! PSLEAFLOC index;
//! ```
//!
//! ## Arguments
//!
//! 1. `index` (VE, written): for each leaf, the position (from 1) of its local expansion
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/pstore/psleafloc.rosy"))]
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

/// `PSLEAFLOC`: see the [module documentation](self).
#[derive(Debug)]
pub struct PsleaflocStatement {
    /// For each leaf, the position (from 1) of its local expansion.
    pub index: VariableIdentifier,
}

impl PsleaflocStatement {
    /// Each argument, and what PSLEAFLOC does with it.
    fn args(&self) -> [(&VariableIdentifier, ArgUse); 1] {
        [
            (&self.index, ArgUse::WritesList),
        ]
    }
}

impl FromRule for PsleaflocStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [index] = variables(pair, Rule::psleafloc, "PSLEAFLOC", ["index"])?;
        Ok(Some(PsleaflocStatement { index }))
    }
}

impl Transpile for PsleaflocStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        transpile_call("PSLEAFLOC", "psleafloc", &self.args(), context)
    }
}

impl TranspileableStatement for PsleaflocStatement {
    /// A variable that only PSLEAFLOC writes takes its type from here.
    fn wire_inference_edges(
        &self,
        resolver: &mut TypeResolver,
        ctx: &mut ScopeContext,
        source_location: SourceLocation,
    ) -> Option<Result<()>> {
        Some(infer_written("PSLEAFLOC", &self.args(), resolver, ctx, source_location))
    }
}
