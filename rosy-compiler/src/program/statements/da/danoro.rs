//! # DANORO Statement (DA Odd Orders / Maximum Norms)
//!
//! Rosy syntax removes the odd-order terms of a DA; COSY syntax computes
//! the maximum norms of its power-sorted parts.
//!
//! ## Syntax
//!
//! ```text
//! DANORO da_var;               { Rosy syntax (.rosy) }
//! DANORO F i m C N;            { COSY syntax (.fox) }
//! ```
//!
//! Rosy syntax: `da_var` (DA or DA array, in/out) keeps only its
//! even-order terms (constant, quadratic, quartic, ...).
//!
//! > **COSY note**: in a `.fox` file DANORO takes COSY's arguments and
//! > computes COSY's result (rosy-team/rosy#123 finding 36). The terms of
//! > `F` (a DA) are sorted by their power of x_i (by their order when
//! > i = 0; under DANOTW powers are divided by the weight); `C(k+1)` (an
//! > array) gets the largest |coefficient| of the power-k part and `N` the
//! > highest power. Only C(1..N+1) is written. As in COSY 10.2, `i` and
//! > `m` are rounded, and COSY's messages stop the program when C is not
//! > an array, i is outside 0..=nv, or m < N+1. Nothing is truncated at
//! > the momentary DANOT order. Rosy's one-argument form is not accepted
//! > in a `.fox` file, nor COSY's in a `.rosy` file.
//!
//! ## Example
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/da/danoro.rosy"))]
//! ```

use anyhow::{Context, Error, Result, ensure};
use std::collections::BTreeSet;

use super::DanormCosyArgs;
use crate::{
    ast::*,
    program::expressions::Expr,
    transpile::{
        TranspilationInputContext, TranspilationOutput, Transpile, TranspileableStatement,
    },
};

/// The two argument forms of DANORO.
#[derive(Debug)]
pub enum DanoroStatement {
    /// Rosy's `DANORO da_var;`.
    Rosy { da_expr: Expr },
    /// COSY's `DANORO F i m C N;`.
    Cosy(DanormCosyArgs),
}

impl FromRule for DanoroStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        ensure!(
            pair.as_rule() == Rule::danoro,
            "Expected `danoro` rule when building DANORO statement, found: {:?}",
            pair.as_rule()
        );
        let (args, cosy) =
            super::cosy_or_rosy_args(pair, "DANORO", "DANORO da_var", "DANORO F i m C N")?;
        Ok(Some(if cosy {
            DanoroStatement::Cosy(DanormCosyArgs::from_args(args, "DANORO")?)
        } else {
            DanoroStatement::Rosy {
                da_expr: args
                    .into_iter()
                    .next()
                    .context("Missing da_var in DANORO")?,
            }
        }))
    }
}

impl Transpile for DanoroStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        let mut requested_variables = BTreeSet::new();
        let serialization = match self {
            DanoroStatement::Rosy { da_expr } => {
                let da_output = super::transpile_arg(
                    da_expr,
                    "da_var",
                    "DANORO",
                    context,
                    &mut requested_variables,
                )?;
                format!(
                    "rosy_lib::core::da_ops::rosy_danoro({})?;",
                    da_output.as_mut_ref()
                )
            }
            DanoroStatement::Cosy(args) => args.transpile(
                "DANORO",
                "rosy_danoro_cosy",
                context,
                &mut requested_variables,
            )?,
        };
        Ok(TranspilationOutput {
            serialization,
            requested_variables,
            ..Default::default()
        })
    }
}

impl TranspileableStatement for DanoroStatement {}
