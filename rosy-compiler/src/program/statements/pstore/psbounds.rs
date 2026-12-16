//! # PSBOUNDS
//!
//! The cube the last `PSBUILD` built the tree in, in the beam's rest frame,
//! as fmmcpp's `findBoxBoundary` computes it. An error before the first
//! `PSBUILD`.
//!
//! ## Syntax
//!
//! ```text
//! PSBOUNDS xmin ymin zmin dzero;
//! ```
//!
//! ## Arguments
//!
//! 1. `xmin` (RE, written): the cube's lowest x
//! 2. `ymin` (RE, written): its lowest y
//! 3. `zmin` (RE, written): its lowest z
//! 4. `dzero` (RE, written): its side: the largest extent of the particles plus 1E-11, so scaled coordinates stay below 1
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/pstore/psbounds.rosy"))]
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

/// `PSBOUNDS`: see the [module documentation](self).
#[derive(Debug)]
pub struct PsboundsStatement {
    /// The cube's lowest x.
    pub xmin: VariableIdentifier,
    /// Its lowest y.
    pub ymin: VariableIdentifier,
    /// Its lowest z.
    pub zmin: VariableIdentifier,
    /// Its side: the largest extent of the particles plus 1E-11, so scaled coordinates stay below 1.
    pub dzero: VariableIdentifier,
}

impl PsboundsStatement {
    /// Each argument, and what PSBOUNDS does with it.
    fn args(&self) -> [(&VariableIdentifier, ArgUse); 4] {
        [
            (&self.xmin, ArgUse::WritesReal),
            (&self.ymin, ArgUse::WritesReal),
            (&self.zmin, ArgUse::WritesReal),
            (&self.dzero, ArgUse::WritesReal),
        ]
    }
}

impl FromRule for PsboundsStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [xmin, ymin, zmin, dzero] = variables(pair, Rule::psbounds, "PSBOUNDS", ["xmin", "ymin", "zmin", "dzero"])?;
        Ok(Some(PsboundsStatement { xmin, ymin, zmin, dzero }))
    }
}

impl Transpile for PsboundsStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        transpile_call("PSBOUNDS", "psbounds", &self.args(), context)
    }
}

impl TranspileableStatement for PsboundsStatement {
    /// A variable that only PSBOUNDS writes takes its type from here.
    fn wire_inference_edges(
        &self,
        resolver: &mut TypeResolver,
        ctx: &mut ScopeContext,
        source_location: SourceLocation,
    ) -> Option<Result<()>> {
        Some(infer_written("PSBOUNDS", &self.args(), resolver, ctx, source_location))
    }
}
