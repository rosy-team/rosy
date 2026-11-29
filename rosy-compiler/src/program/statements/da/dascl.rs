//! # DASCL Statement (DA Scale)
//!
//! Rosy syntax scales all coefficients of a DA; COSY syntax scales one
//! independent variable.
//!
//! ## Syntax
//!
//! ```text
//! DASCL da_var scalar;         { Rosy syntax (.rosy) }
//! DASCL F i a G;               { COSY syntax (.fox) }
//! ```
//!
//! Rosy syntax: `da_var` (DA or DA array, in/out) is multiplied in place
//! by `scalar` (RE).
//!
//! > **COSY note**: in a `.fox` file DASCL takes COSY's arguments and
//! > computes COSY's result (rosy-team/rosy#123 finding 36): `G` (any
//! > variable) gets `F` (a DA) with x_i replaced by a·x_i, i.e. each term
//! > times a^(power of x_i in it). As in COSY 10.2, `i` is rounded and must
//! > be 1..=nv (`$$$ ERROR IN DASCL, VARIABLE IS OUT OF RANGE`), terms that
//! > become smaller than DAEPS are dropped, nothing is truncated at the
//! > momentary DANOT order, and `F` may also be `G`. Rosy's two-argument
//! > form is not accepted in a `.fox` file, nor COSY's in a `.rosy` file.
//!
//! ## Example
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/da/dascl.rosy"))]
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

/// The two argument forms of DASCL.
#[derive(Debug)]
pub enum DasclStatement {
    /// Rosy's `DASCL da_var scalar;`.
    Rosy { da_expr: Expr, scalar_expr: Expr },
    /// COSY's `DASCL F i a G;`.
    Cosy {
        da_expr: Expr,
        index_expr: Expr,
        factor_expr: Expr,
        dest_expr: Expr,
    },
}

impl FromRule for DasclStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        ensure!(
            pair.as_rule() == Rule::dascl,
            "Expected `dascl` rule when building DASCL statement, found: {:?}",
            pair.as_rule()
        );
        let (args, cosy) =
            super::cosy_or_rosy_args(pair, "DASCL", "DASCL da_var scalar", "DASCL F i a G")?;
        let mut args = args.into_iter();
        let mut next = |what: &str| {
            args.next()
                .with_context(|| format!("Missing {what} in DASCL"))
        };
        Ok(Some(if cosy {
            DasclStatement::Cosy {
                da_expr: next("F")?,
                index_expr: next("i")?,
                factor_expr: next("a")?,
                dest_expr: next("G")?,
            }
        } else {
            DasclStatement::Rosy {
                da_expr: next("da_var")?,
                scalar_expr: next("scalar")?,
            }
        }))
    }
}

impl Transpile for DasclStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        let mut requested_variables = BTreeSet::new();
        let serialization = match self {
            DasclStatement::Rosy {
                da_expr,
                scalar_expr,
            } => {
                let da_output = super::transpile_arg(
                    da_expr,
                    "da_var",
                    "DASCL",
                    context,
                    &mut requested_variables,
                )?;
                let scalar_output = super::transpile_arg(
                    scalar_expr,
                    "scalar",
                    "DASCL",
                    context,
                    &mut requested_variables,
                )?;
                format!(
                    "rosy_lib::core::da_ops::rosy_dascl({}, rosy_as_f64(&({})))?;",
                    da_output.as_mut_ref(),
                    scalar_output.as_value(),
                )
            }
            DasclStatement::Cosy {
                da_expr,
                index_expr,
                factor_expr,
                dest_expr,
            } => {
                let r = &mut requested_variables;
                let da_output = super::transpile_arg(da_expr, "F", "DASCL", context, r)?;
                let index_output = super::transpile_arg(index_expr, "i", "DASCL", context, r)?;
                let factor_output = super::transpile_arg(factor_expr, "a", "DASCL", context, r)?;
                let dest_mut = super::output_mut_ref(dest_expr, "G", "DASCL", context, r)?;
                // The input is read before G is written, so F may be G.
                format!(
                    "{{ let __dascl_in = rosy_lib::DaCdSrc::da_cd_value({}); rosy_lib::core::da_ops::rosy_dascl_cosy(&__dascl_in, rosy_as_f64(&({})), rosy_as_f64(&({})), {})?; }}",
                    da_output.as_ref(),
                    index_output.as_value(),
                    factor_output.as_value(),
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

impl TranspileableStatement for DasclStatement {
    // COSY's result cell holds a DA.
    fn wire_inference_edges(
        &self,
        resolver: &mut crate::resolve::TypeResolver,
        ctx: &mut crate::resolve::ScopeContext,
        _source_location: crate::program::statements::SourceLocation,
    ) -> Option<Result<()>> {
        let DasclStatement::Cosy { dest_expr, .. } = self else {
            return None;
        };
        super::wire_da_result_cell(dest_expr, resolver, ctx, "DASCL");
        Some(Ok(()))
    }
}
