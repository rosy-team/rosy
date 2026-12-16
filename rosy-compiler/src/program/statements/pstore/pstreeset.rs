//! # PSTREESET
//!
//! Tree coordinates for the first `count` particles this process holds, in
//! `PSGET` order. The next `PSBUILD` builds from them as given, instead of
//! boosting those particles' positions, and then forgets them. Lets a
//! restarted program build exactly the tree it saved with `PSTREEALL`.
//!
//! ## Syntax
//!
//! ```text
//! PSTREESET bx by bz count;
//! ```
//!
//! ## Arguments
//!
//! 1. `bx` (VE, read): x tree coordinates
//! 2. `by` (VE, read): y tree coordinates
//! 3. `bz` (VE, read): z tree coordinates
//! 4. `count` (RE, read): how many particles, from the first in `PSGET` order, get coordinates
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/pstore/pstreeset.rosy"))]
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

/// `PSTREESET`: see the [module documentation](self).
#[derive(Debug)]
pub struct PstreesetStatement {
    /// X tree coordinates.
    pub bx: VariableIdentifier,
    /// Y tree coordinates.
    pub by: VariableIdentifier,
    /// Z tree coordinates.
    pub bz: VariableIdentifier,
    /// How many particles, from the first in `PSGET` order, get coordinates.
    pub count: VariableIdentifier,
}

impl PstreesetStatement {
    /// Each argument, and what PSTREESET does with it.
    fn args(&self) -> [(&VariableIdentifier, ArgUse); 4] {
        [
            (&self.bx, ArgUse::Reads),
            (&self.by, ArgUse::Reads),
            (&self.bz, ArgUse::Reads),
            (&self.count, ArgUse::Reads),
        ]
    }
}

impl FromRule for PstreesetStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [bx, by, bz, count] = variables(pair, Rule::pstreeset, "PSTREESET", ["bx", "by", "bz", "count"])?;
        Ok(Some(PstreesetStatement { bx, by, bz, count }))
    }
}

impl Transpile for PstreesetStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        transpile_call("PSTREESET", "pstreeset", &self.args(), context)
    }
}

impl TranspileableStatement for PstreesetStatement {}
