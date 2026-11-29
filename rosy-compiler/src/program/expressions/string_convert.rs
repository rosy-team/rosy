//! # ST() — String Conversion
//!
//! Converts a real, string, logical or complex number to its string
//! representation, as COSY does. Commonly used in `WRITE` statements for
//! output formatting. COSY's ST takes no vector, DA or CD: those stop the
//! program with `$$$ ERROR IN FUNCTION ST, ARGUMENT HAS WRONG TYPE: <type>`
//! (`WRITE` itself prints them).
//!
//! ## Syntax
//!
//! ```text
//! ST(expr)
//! ```
//!
//! ## Example
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/expressions/functions/conversion/string_convert.rosy"))]
//! ```

use crate::program::expressions::Expr;
use crate::transpile::{
    TranspilationInputContext, TranspilationOutput, Transpile, TranspileableExpr, ValueKind,
};
use anyhow::{Error, Result, anyhow};

/// `WRITE`'s text of one argument: `RosyST::rosy_write_text`, which is
/// `ST`-like text except that a real gets COSY's 24-column WRITE field.
pub fn string_convert_transpile_helper(
    expr: &Expr,
    context: &mut TranspilationInputContext,
) -> Result<TranspilationOutput, Vec<Error>> {
    let expr_type = expr.type_of(context).map_err(|e| vec![e])?;
    let _ = rosy_lib::unary_return_type("ST", &expr_type).ok_or(vec![anyhow!(
        "Cannot convert type '{}' to 'ST'!",
        expr_type
    )])?;

    let inner_output = expr.transpile(context).map_err(|e| {
        e.into_iter()
            .map(|err| err.context("...while transpiling expression for STRING conversion"))
            .collect::<Vec<Error>>()
    })?;

    let serialization = format!("RosyST::rosy_write_text({})", inner_output.as_ref());
    Ok(TranspilationOutput {
        serialization,
        requested_variables: inner_output.requested_variables,
        value_kind: ValueKind::Owned,
        element: None,
    })
}
