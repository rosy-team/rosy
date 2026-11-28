//! # INTPOL Statement
//!
//! Fills an array with the coefficients of COSY's interpolating polynomial of
//! order n: the odd polynomial of degree 2n+1 with P(1) = 1 and
//! P^(i)(1) = 0 for i = 1, ..., n (so it rises smoothly from -1 to 1).
//!
//! ## Syntax
//!
//! ```text
//! INTPOL v c;
//! ```
//!
//! | Arg | Role                                              |
//! |-----|---------------------------------------------------|
//! | v   | coefficient array (output), at least 2n+2 entries |
//! | c   | order n (RE, truncated to an integer, 1..10)      |
//!
//! v(i) is the coefficient of x^(i-1). The derivation and the exact formula
//! are in `rosy_lib::core::intpol`.
//!
//! ## Example
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/math/intpol.rosy"))]
//! ```

use anyhow::{Context, Error, Result, ensure};
use std::collections::BTreeSet;

use crate::{
    ast::*,
    program::expressions::{Expr, core::variable_identifier::VariableIdentifier},
    transpile::{
        TranspilationInputContext, TranspilationOutput, Transpile, TranspileableStatement,
        VariableScope, add_context_to_all,
    },
};

/// AST node for `INTPOL v c;`.
#[derive(Debug)]
pub struct IntpolStatement {
    /// v — coefficient array (VE output variable)
    pub coeff_var: VariableIdentifier,
    /// c — order n (RE expression, used as integer)
    pub n_expr: Expr,
}

impl FromRule for IntpolStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        ensure!(
            pair.as_rule() == Rule::intpol,
            "Expected `intpol` rule when building INTPOL statement, found: {:?}",
            pair.as_rule()
        );

        let mut inner = pair.into_inner();

        let coeff_pair = inner
            .next()
            .context("Missing coefficient array variable in INTPOL!")?;
        let coeff_var = VariableIdentifier::from_rule(coeff_pair)
            .context("Failed to build coefficient array variable identifier in INTPOL")?
            .ok_or_else(|| {
                anyhow::anyhow!("Expected coefficient array variable identifier in INTPOL")
            })?;

        let n_pair = inner
            .next()
            .context("Missing order expression in INTPOL!")?;
        let n_expr = Expr::from_rule(n_pair)
            .context("Failed to build order expression in INTPOL")?
            .ok_or_else(|| anyhow::anyhow!("Expected order expression in INTPOL"))?;

        Ok(Some(IntpolStatement { coeff_var, n_expr }))
    }
}

impl Transpile for IntpolStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        let mut requested_variables = BTreeSet::new();

        let coeff_out = self.coeff_var.transpile(context).map_err(|e| {
            add_context_to_all(
                e,
                "...while transpiling coefficient variable in INTPOL".to_string(),
            )
        })?;
        requested_variables.extend(coeff_out.requested_variables.clone());

        let n_out = self.n_expr.transpile(context).map_err(|e| {
            add_context_to_all(
                e,
                "...while transpiling order expression in INTPOL".to_string(),
            )
        })?;
        requested_variables.extend(n_out.requested_variables.iter().cloned());

        let dereference = match context
            .variables
            .get(&self.coeff_var.name)
            .ok_or_else(|| {
                vec![anyhow::anyhow!(
                    "Variable '{}' is not defined in this scope!",
                    self.coeff_var.name
                )]
            })?
            .scope
        {
            VariableScope::Local => "",
            VariableScope::Arg => "*",
            VariableScope::Higher => {
                requested_variables.insert(self.coeff_var.name.clone());
                "*"
            }
        };

        // The polynomial and COSY's bound and length checks are in
        // rosy_lib::core::intpol. Parens around `({deref}{dest})` matter when
        // scope is Arg/Higher.
        let serialization = format!(
            "rosy_lib::core::intpol::rosy_intpol(&mut ({deref}{dest}), rosy_as_f64(&({n})))?;",
            n = n_out.as_value(),
            deref = dereference,
            dest = coeff_out.serialization,
        );

        Ok(TranspilationOutput {
            serialization,
            requested_variables,
            ..Default::default()
        })
    }
}

impl TranspileableStatement for IntpolStatement {}
