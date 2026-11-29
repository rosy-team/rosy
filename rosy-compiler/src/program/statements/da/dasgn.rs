//! # DASGN Statement (DA Signs)
//!
//! Rosy syntax negates a DA; COSY syntax flips the signs of variables to
//! make the leading linear coefficients positive.
//!
//! ## Syntax
//!
//! ```text
//! DASGN da_var;                { Rosy syntax (.rosy) }
//! DASGN F n S G;               { COSY syntax (.fox) }
//! ```
//!
//! Rosy syntax: every coefficient of `da_var` (DA or DA array, in/out) is
//! negated in place.
//!
//! > **COSY note**: in a `.fox` file DASGN takes COSY's arguments and
//! > computes COSY's result (rosy-team/rosy#123 finding 36). For each of
//! > x_1..x_n, `S(i)` (an array) gets -1 if the linear coefficient of x_i
//! > in `F` (a DA) is negative and 1 otherwise, and `G` (any variable) gets
//! > F(S(1)x_1, ..., S(n)x_n, x_n+1, ...), whose first n linear
//! > coefficients are then positive. As in COSY 10.2, `n` is rounded, `n`
//! > above the number of variables stops (`$$$ ERROR IN DASGN, 2ND ARGUMENT
//! > > DA DIMENSION NVMAX`), `n` <= 0 leaves S alone, S(n+1...) is not
//! > touched, and when no sign flips G is a copy of F that drops terms
//! > above the momentary DANOT order (a flipped G keeps them). `F` may
//! > also be `G`. Rosy's one-argument form is not accepted in a `.fox`
//! > file, nor COSY's in a `.rosy` file.
//!
//! ## Example
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/da/dasgn.rosy"))]
//! ```

use anyhow::{Context, Error, Result, ensure};
use std::collections::BTreeSet;

use crate::{
    ast::*,
    program::expressions::Expr,
    transpile::{
        TranspilationInputContext, TranspilationOutput, Transpile, TranspileableStatement,
    },
};

/// The two argument forms of DASGN.
#[derive(Debug)]
pub enum DasgnStatement {
    /// Rosy's `DASGN da_var;`.
    Rosy { da_expr: Expr },
    /// COSY's `DASGN F n S G;`.
    Cosy {
        da_expr: Expr,
        count_expr: Expr,
        signs_expr: Expr,
        dest_expr: Expr,
    },
}

impl FromRule for DasgnStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        ensure!(
            pair.as_rule() == Rule::dasgn,
            "Expected `dasgn` rule when building DASGN statement, found: {:?}",
            pair.as_rule()
        );
        let (args, cosy) =
            super::cosy_or_rosy_args(pair, "DASGN", "DASGN da_var", "DASGN F n S G")?;
        let mut args = args.into_iter();
        let mut next = |what: &str| {
            args.next()
                .with_context(|| format!("Missing {what} in DASGN"))
        };
        Ok(Some(if cosy {
            DasgnStatement::Cosy {
                da_expr: next("F")?,
                count_expr: next("n")?,
                signs_expr: next("S")?,
                dest_expr: next("G")?,
            }
        } else {
            DasgnStatement::Rosy {
                da_expr: next("da_var")?,
            }
        }))
    }
}

impl Transpile for DasgnStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        let mut requested_variables = BTreeSet::new();
        let r = &mut requested_variables;
        let serialization = match self {
            DasgnStatement::Rosy { da_expr } => {
                let da_output = super::transpile_arg(da_expr, "da_var", "DASGN", context, r)?;
                format!(
                    "rosy_lib::core::da_ops::rosy_dasgn({})?;",
                    da_output.as_mut_ref()
                )
            }
            DasgnStatement::Cosy {
                da_expr,
                count_expr,
                signs_expr,
                dest_expr,
            } => {
                let da_output = super::transpile_arg(da_expr, "F", "DASGN", context, r)?;
                let count_output = super::transpile_arg(count_expr, "n", "DASGN", context, r)?;
                let signs_mut = super::output_mut_ref(signs_expr, "S", "DASGN", context, r)?;
                let dest_mut = super::output_mut_ref(dest_expr, "G", "DASGN", context, r)?;
                // The input is read before G is written, so F may be G.
                format!(
                    "{{ let __dasgn_in = rosy_lib::DaCdSrc::da_cd_value({}); rosy_lib::core::da_ops::rosy_dasgn_cosy(&__dasgn_in, rosy_as_f64(&({})), {}, {})?; }}",
                    da_output.as_ref(),
                    count_output.as_value(),
                    signs_mut,
                    dest_mut,
                )
            }
        };

        Ok(TranspilationOutput {
            serialization,
            requested_variables,
            ..Default::default()
        })
    }
}

impl TranspileableStatement for DasgnStatement {
    // COSY's result cell holds a DA.
    fn wire_inference_edges(
        &self,
        resolver: &mut crate::resolve::TypeResolver,
        ctx: &mut crate::resolve::ScopeContext,
        _source_location: crate::program::statements::SourceLocation,
    ) -> Option<Result<()>> {
        let DasgnStatement::Cosy { dest_expr, .. } = self else {
            return None;
        };
        super::wire_da_result_cell(dest_expr, resolver, ctx, "DASGN");
        Some(Ok(()))
    }
}
