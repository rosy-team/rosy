//! # MTREE Statement
//!
//! Computes the tree representation of a DA array for fast polynomial
//! evaluation (COSY 10.2's MTREE; see `rosy_lib::core::mtree`).
//!
//! ## Syntax
//!
//! ```text
//! MTREE da_array elements coeff_array steer1 steer2 elements2 tree_length;
//! ```
//!
//! - `da_array`    — input DA vectors
//! - `elements`    — number of DA vectors IB (RE)
//! - `coeff_array` — output C: C(I + (J-1)*elements2) is node I's
//!   coefficient in vector J
//! - `steer1`      — output L: node levels (orders); L(TL+1) = 1
//! - `steer2`      — output V: the variable each node multiplies by
//! - `elements2`   — input LARR: C's stride between vectors (RE)
//! - `tree_length` — output TL: the number of nodes (RE)
//!
//! ## Example
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/da/mtree.rosy"))]
//! ```

use anyhow::{Context, Error, Result, ensure};
use std::collections::BTreeSet;

use crate::{
    ast::*,
    program::expressions::Expr,
    transpile::{
        TranspilationInputContext, TranspilationOutput, Transpile, TranspileableStatement,
        add_context_to_all,
    },
};

#[derive(Debug)]
pub struct MtreeStatement {
    pub da_array_expr: Expr,
    pub elements_expr: Expr,
    pub coeff_array_expr: Expr,
    pub steer1_expr: Expr,
    pub steer2_expr: Expr,
    pub elements2_expr: Expr,
    pub tree_length_expr: Expr,
}

impl FromRule for MtreeStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        ensure!(
            pair.as_rule() == Rule::mtree,
            "Expected `mtree` rule when building MTREE statement, found: {:?}",
            pair.as_rule()
        );

        let mut inner = pair.into_inner();

        let da_array_pair = inner
            .next()
            .context("Missing DA array parameter in MTREE!")?;
        let da_array_expr = Expr::from_rule(da_array_pair)
            .context("Failed to build DA array expression in MTREE")?
            .ok_or_else(|| anyhow::anyhow!("Expected DA array expression in MTREE"))?;

        let elements_pair = inner
            .next()
            .context("Missing elements parameter in MTREE!")?;
        let elements_expr = Expr::from_rule(elements_pair)
            .context("Failed to build elements expression in MTREE")?
            .ok_or_else(|| anyhow::anyhow!("Expected elements expression in MTREE"))?;

        let coeff_pair = inner
            .next()
            .context("Missing coeff_array parameter in MTREE!")?;
        let coeff_array_expr = Expr::from_rule(coeff_pair)
            .context("Failed to build coeff_array expression in MTREE")?
            .ok_or_else(|| anyhow::anyhow!("Expected coeff_array expression in MTREE"))?;

        let steer1_pair = inner.next().context("Missing steer1 parameter in MTREE!")?;
        let steer1_expr = Expr::from_rule(steer1_pair)
            .context("Failed to build steer1 expression in MTREE")?
            .ok_or_else(|| anyhow::anyhow!("Expected steer1 expression in MTREE"))?;

        let steer2_pair = inner.next().context("Missing steer2 parameter in MTREE!")?;
        let steer2_expr = Expr::from_rule(steer2_pair)
            .context("Failed to build steer2 expression in MTREE")?
            .ok_or_else(|| anyhow::anyhow!("Expected steer2 expression in MTREE"))?;

        let elements2_pair = inner
            .next()
            .context("Missing elements2 parameter in MTREE!")?;
        let elements2_expr = Expr::from_rule(elements2_pair)
            .context("Failed to build elements2 expression in MTREE")?
            .ok_or_else(|| anyhow::anyhow!("Expected elements2 expression in MTREE"))?;

        let tree_length_pair = inner
            .next()
            .context("Missing tree_length parameter in MTREE!")?;
        let tree_length_expr = Expr::from_rule(tree_length_pair)
            .context("Failed to build tree_length expression in MTREE")?
            .ok_or_else(|| anyhow::anyhow!("Expected tree_length expression in MTREE"))?;

        Ok(Some(MtreeStatement {
            da_array_expr,
            elements_expr,
            coeff_array_expr,
            steer1_expr,
            steer2_expr,
            elements2_expr,
            tree_length_expr,
        }))
    }
}

impl Transpile for MtreeStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        let mut requested_variables = BTreeSet::new();

        let da_array_output = self.da_array_expr.transpile(context).map_err(|e| {
            add_context_to_all(e, "...while transpiling DA array in MTREE".to_string())
        })?;
        requested_variables.extend(da_array_output.requested_variables.iter().cloned());

        let elements_output = self.elements_expr.transpile(context).map_err(|e| {
            add_context_to_all(e, "...while transpiling elements in MTREE".to_string())
        })?;
        requested_variables.extend(elements_output.requested_variables.iter().cloned());

        let coeff_output = self.coeff_array_expr.transpile(context).map_err(|e| {
            add_context_to_all(e, "...while transpiling coeff_array in MTREE".to_string())
        })?;
        requested_variables.extend(coeff_output.requested_variables.clone());

        let steer1_output = self.steer1_expr.transpile(context).map_err(|e| {
            add_context_to_all(e, "...while transpiling steer1 in MTREE".to_string())
        })?;
        requested_variables.extend(steer1_output.requested_variables.clone());

        let steer2_output = self.steer2_expr.transpile(context).map_err(|e| {
            add_context_to_all(e, "...while transpiling steer2 in MTREE".to_string())
        })?;
        requested_variables.extend(steer2_output.requested_variables.clone());

        let elements2_output = self.elements2_expr.transpile(context).map_err(|e| {
            add_context_to_all(e, "...while transpiling elements2 in MTREE".to_string())
        })?;
        requested_variables.extend(elements2_output.requested_variables.clone());

        let tree_length_output = self.tree_length_expr.transpile(context).map_err(|e| {
            add_context_to_all(e, "...while transpiling tree_length in MTREE".to_string())
        })?;
        requested_variables.extend(tree_length_output.requested_variables.clone());

        // C, L and V are written element by element (the other elements
        // stay), so typed VE / RE arrays and untyped (ANY) COSY cells all
        // take them; LARR (the sixth argument) is an input, C's stride.
        let serialization = format!(
            "{{ let rosy_mtree_out = rosy_lib::core::mtree::rosy_mtree(&rosy_lib::rosy_da_input({da_array}), {elements}, {larr})?; rosy_lib::core::mtree::rosy_store_entries({c}, &rosy_mtree_out.coeffs); rosy_lib::core::mtree::rosy_store_prefix({l}, &rosy_mtree_out.levels); rosy_lib::core::mtree::rosy_store_prefix({v}, &rosy_mtree_out.vars); rosy_lib::SetF64::set_f64({tl}, rosy_mtree_out.nterm); }}",
            da_array = da_array_output.as_ref(),
            elements = elements_output.as_value(),
            larr = elements2_output.as_value(),
            c = coeff_output.as_mut_ref(),
            l = steer1_output.as_mut_ref(),
            v = steer2_output.as_mut_ref(),
            tl = tree_length_output.as_mut_ref(),
        );

        Ok(TranspilationOutput {
            serialization,
            requested_variables,
            ..Default::default()
        })
    }
}

impl TranspileableStatement for MtreeStatement {}
