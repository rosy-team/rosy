//! # PSHALO
//!
//! Refreshes this process's copies of other processes' particles (the halo)
//! after `PSPUT` changed them. The next `PSGET` returns the new values.
//!
//! ## Syntax
//!
//! ```text
//! PSHALO;
//! ```
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/pstore/pshalo.rosy"))]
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

/// `PSHALO`: see the [module documentation](self).
#[derive(Debug)]
pub struct PshaloStatement {}

impl PshaloStatement {
    /// Each argument, and what PSHALO does with it.
    fn args(&self) -> [(&VariableIdentifier, ArgUse); 0] {
        []
    }
}

impl FromRule for PshaloStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [] = variables(pair, Rule::pshalo, "PSHALO", [])?;
        Ok(Some(PshaloStatement {}))
    }
}

impl Transpile for PshaloStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        transpile_call("PSHALO", "pshalo", &self.args(), context)
    }
}

impl TranspileableStatement for PshaloStatement {}
