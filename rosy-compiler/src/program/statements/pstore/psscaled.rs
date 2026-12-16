//! # PSSCALED
//!
//! Positions in the unit cube the last `PSBUILD` built the tree in (boosted
//! into the rest frame, then scaled into 0 to 1), for the same entries as
//! `PSGET`, in the same order. An error before the first `PSBUILD`.
//!
//! ## Syntax
//!
//! ```text
//! PSSCALED sx sy sz;
//! ```
//!
//! ## Arguments
//!
//! 1. `sx` (VE, written): x coordinates in the unit cube
//! 2. `sy` (VE, written): y coordinates in the unit cube
//! 3. `sz` (VE, written): z coordinates in the unit cube
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/pstore/psscaled.rosy"))]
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

/// `PSSCALED`: see the [module documentation](self).
#[derive(Debug)]
pub struct PsscaledStatement {
    /// X coordinates in the unit cube.
    pub sx: VariableIdentifier,
    /// Y coordinates in the unit cube.
    pub sy: VariableIdentifier,
    /// Z coordinates in the unit cube.
    pub sz: VariableIdentifier,
}

impl PsscaledStatement {
    /// Each argument, and what PSSCALED does with it.
    fn args(&self) -> [(&VariableIdentifier, ArgUse); 3] {
        [
            (&self.sx, ArgUse::WritesList),
            (&self.sy, ArgUse::WritesList),
            (&self.sz, ArgUse::WritesList),
        ]
    }
}

impl FromRule for PsscaledStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [sx, sy, sz] = variables(pair, Rule::psscaled, "PSSCALED", ["sx", "sy", "sz"])?;
        Ok(Some(PsscaledStatement { sx, sy, sz }))
    }
}

impl Transpile for PsscaledStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        transpile_call("PSSCALED", "psscaled", &self.args(), context)
    }
}

impl TranspileableStatement for PsscaledStatement {
    /// A variable that only PSSCALED writes takes its type from here.
    fn wire_inference_edges(
        &self,
        resolver: &mut TypeResolver,
        ctx: &mut ScopeContext,
        source_location: SourceLocation,
    ) -> Option<Result<()>> {
        Some(infer_written("PSSCALED", &self.args(), resolver, ctx, source_location))
    }
}
