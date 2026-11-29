//! # Unary Negation (`-expr`)
//!
//! Negates a numeric value. Transpiled as `0 - expr` using the subtraction operator.
//!
//! ## Syntax
//!
//! ```text
//! -expr
//! ```
//!
//! ## Supported Types
//!
//! Any type that supports `RE - T`, including RE, CM, VE, DA, CD.
//!
//! ## Example
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/expressions/operators/unary/neg.rosy"))]
//! ```

use std::collections::BTreeSet;
use std::collections::HashSet;

use crate::ast::{FromRule, Rule};
use crate::program::expressions::Expr;
use crate::resolve::{ExprRecipe, ScopeContext, TypeResolver, TypeSlot};
use crate::transpile::{
    TranspilationInputContext, TranspilationOutput, Transpile, TranspileableExpr, ValueKind,
};
use anyhow::{Error, Result, anyhow};
use rosy_lib::RosyType;

/// Unary negation expression: `-expr`
/// Transpiled as `0 - expr` using the existing subtraction operator.
#[derive(Debug)]
pub struct NegExpr {
    pub operand: Box<Expr>,
}

impl FromRule for NegExpr {
    fn from_rule(_pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        // NegExpr is created directly in the Pratt parser's map_primary, not via FromRule
        anyhow::bail!("NegExpr should be created by the Pratt parser, not FromRule")
    }
}

impl TranspileableExpr for NegExpr {
    fn type_of(&self, context: &TranspilationInputContext) -> Result<RosyType> {
        // Negation has the same type as its operand (validated via subtraction from 0)
        let operand_type = self.operand.type_of(context)?;
        // A whole array: COSY stops at run time (rosy_neg_array).
        if operand_type.dimensions > 0 {
            return Ok(operand_type);
        }
        // Use the sub registry to check: RE - operand_type should work
        rosy_lib::UnaryOp::Neg
            .return_type(&operand_type)
            .ok_or_else(|| {
                anyhow!(
                    "Cannot negate type '{}' (no subtraction from RE defined)",
                    operand_type
                )
            })
    }
    fn discover_expr_function_calls(
        &self,
        resolver: &mut TypeResolver,
        ctx: &ScopeContext,
    ) -> Option<Result<()>> {
        Some(resolver.discover_expr_function_calls(&self.operand, ctx))
    }
    fn build_expr_recipe(
        &self,
        resolver: &TypeResolver,
        ctx: &ScopeContext,
        deps: &mut HashSet<TypeSlot>,
    ) -> ExprRecipe {
        resolver.build_expr_recipe(&self.operand, ctx, deps)
    }
}

impl Transpile for NegExpr {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        let operand_type = self.operand.type_of(context).map_err(|e| vec![e])?;
        let mut errors = Vec::new();
        let mut requested_variables = BTreeSet::new();

        let operand_output = match self.operand.transpile(context) {
            Ok(output) => output,
            Err(mut e) => {
                for err in e.drain(..) {
                    errors.push(err.context("...while transpiling operand of negation"));
                }
                TranspilationOutput::default()
            }
        };
        requested_variables.extend(operand_output.requested_variables.iter().cloned());

        use rosy_lib::RosyBaseType;
        // Negation flips the sign of a zero (`-Z` of 0 is -0, as in COSY),
        // which `0 - x` doesn't: RosyNeg (rosy-team/rosy#123 finding 60).
        let serialization = if operand_type.dimensions > 0 {
            // `-A` of a whole array stops, as in COSY (its `*` takes no
            // array), whatever the element kind.
            // The turbofish names the array type (`Vec<RosyValue>` for a
            // cell array, so an assignment doesn't box it again).
            format!(
                "rosy_lib::operators::neg::rosy_neg_array::<{}>({})?",
                operand_type.as_rust_type(),
                operand_output.as_ref()
            )
        } else if operand_type.is_any() {
            crate::transpile::emit_unwrap_rosy_value(
                format!(
                    "RosyNeg::rosy_neg({})?",
                    crate::transpile::emit_as_rosy_value_ref(&operand_output, &operand_type)
                ),
                &operand_type,
            )
        } else if operand_type.base_type == RosyBaseType::RE && operand_type.dimensions == 0 {
            format!("(-{})", operand_output.as_value())
        } else if operand_type.dimensions == 0
            && matches!(
                operand_type.base_type,
                RosyBaseType::CM | RosyBaseType::VE | RosyBaseType::DA | RosyBaseType::CD
            )
        {
            format!("RosyNeg::rosy_neg({})?", operand_output.as_ref())
        } else {
            format!("RosySub::rosy_sub(&0.0f64, {})?", operand_output.as_ref())
        };

        if errors.is_empty() {
            Ok(TranspilationOutput {
                serialization,
                requested_variables,
                value_kind: ValueKind::Owned,
                element: None,
            })
        } else {
            Err(errors)
        }
    }
}
