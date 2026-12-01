//! # DANORS Statement (DA Small Coefficients / Summation Norms)
//!
//! Rosy syntax removes small coefficients of a DA; COSY syntax computes
//! the summation norms of its power-sorted parts.
//!
//! ## Syntax
//!
//! ```text
//! DANORS da_var threshold;     { Rosy syntax (.rosy) }
//! DANORS F i m C N;            { COSY syntax (.fox) }
//! ```
//!
//! Rosy syntax: `da_var` (DA or DA array, in/out) keeps only the terms
//! with |coefficient| >= `threshold` (RE).
//!
//! > **COSY note**: in a `.fox` file DANORS takes COSY's arguments and
//! > computes COSY's result (rosy-team/rosy#123 finding 36): the same as
//! > COSY's DANORO (see [`super::danoro`]) with each norm the sum of the
//! > |coefficients| of the power-k part instead of the largest one.
//! > Rosy's two-argument form is not accepted in a `.fox` file, nor
//! > COSY's in a `.rosy` file.
//!
//! ## Example
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/da/danors.rosy"))]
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

/// The two argument forms of DANORS.
#[derive(Debug)]
pub enum DanorsStatement {
    /// Rosy's `DANORS da_var threshold;`.
    Rosy { da_expr: Expr, threshold_expr: Expr },
    /// COSY's `DANORS F i m C N;`.
    Cosy(DanormCosyArgs),
}

impl FromRule for DanorsStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        ensure!(
            pair.as_rule() == Rule::danors,
            "Expected `danors` rule when building DANORS statement, found: {:?}",
            pair.as_rule()
        );
        let (args, cosy) = super::cosy_or_rosy_args(
            pair,
            "DANORS",
            "DANORS da_var threshold",
            "DANORS F i m C N",
        )?;
        if cosy {
            return Ok(Some(DanorsStatement::Cosy(DanormCosyArgs::from_args(
                args, "DANORS",
            )?)));
        }
        let mut args = args.into_iter();
        Ok(Some(DanorsStatement::Rosy {
            da_expr: args.next().context("Missing da_var in DANORS")?,
            threshold_expr: args.next().context("Missing threshold in DANORS")?,
        }))
    }
}

impl Transpile for DanorsStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        let mut requested_variables = BTreeSet::new();
        let r = &mut requested_variables;
        let serialization = match self {
            DanorsStatement::Rosy {
                da_expr,
                threshold_expr,
            } => {
                let da_output = super::transpile_arg(da_expr, "da_var", "DANORS", context, r)?;
                let threshold_output =
                    super::transpile_arg(threshold_expr, "threshold", "DANORS", context, r)?;
                format!(
                    "rosy_lib::core::da_ops::rosy_danors({}, rosy_as_f64(&({})))?;",
                    da_output.as_mut_ref(),
                    threshold_output.as_value(),
                )
            }
            DanorsStatement::Cosy(args) => {
                args.transpile("DANORS", "rosy_danors_cosy", context, r)?
            }
        };
        Ok(TranspilationOutput {
            serialization,
            requested_variables,
            ..Default::default()
        })
    }
}

impl TranspileableStatement for DanorsStatement {}
