//! # CDNF Statement (Complex DA Normal Form — Homological Equation)
//!
//! Applies the resolvent operator 1/(1-exp(:f2:)) to a CD in Floquet
//! variables, solving the homological equation for normal form analysis:
//! each monomial is multiplied by 1/(1 - exp(i*phi)), phi = (n1-n2)*tune1 +
//! (n3-n4)*tune2 + (n5-n6)*tune3. Resonant terms (a denominator below the DA
//! epsilon, or a triplet (n1-n2, n3-n4, n5-n6) in the resonance list) are
//! dropped. COSY's argument list: the resonance array holds `n_res`
//! triplets, and `first_dim` is its first dimension, which must be 3.
//!
//! ## Syntax
//!
//! ```text
//! CDNF input tune1 tune2 tune3 resonances first_dim n_res result;
//! ```
//!
//! ## Example
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/da/cdnf.rosy"))]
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

/// AST node for `CDNF input t1 t2 t3 resonances first_dim n_res result;`.
#[derive(Debug)]
pub struct CdnfStatement {
    pub input: Expr,
    pub tune1: Expr,
    pub tune2: Expr,
    pub tune3: Expr,
    pub resonances: Expr,
    pub first_dim: Expr,
    pub n_res: Expr,
    pub result: Expr,
}

impl FromRule for CdnfStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        ensure!(
            pair.as_rule() == Rule::cdnf,
            "Expected `cdnf` rule when building CDNF statement, found: {:?}",
            pair.as_rule()
        );

        let mut inner = pair.into_inner();

        let input = Expr::from_rule(inner.next().context("Missing input in CDNF")?)
            .context("Failed to build input expression in CDNF")?
            .ok_or_else(|| anyhow::anyhow!("Expected input expression in CDNF"))?;

        let tune1 = Expr::from_rule(inner.next().context("Missing tune1 in CDNF")?)
            .context("Failed to build tune1 expression in CDNF")?
            .ok_or_else(|| anyhow::anyhow!("Expected tune1 expression in CDNF"))?;

        let tune2 = Expr::from_rule(inner.next().context("Missing tune2 in CDNF")?)
            .context("Failed to build tune2 expression in CDNF")?
            .ok_or_else(|| anyhow::anyhow!("Expected tune2 expression in CDNF"))?;

        let tune3 = Expr::from_rule(inner.next().context("Missing tune3 in CDNF")?)
            .context("Failed to build tune3 expression in CDNF")?
            .ok_or_else(|| anyhow::anyhow!("Expected tune3 expression in CDNF"))?;

        let resonances = Expr::from_rule(inner.next().context("Missing resonances in CDNF")?)
            .context("Failed to build resonances expression in CDNF")?
            .ok_or_else(|| anyhow::anyhow!("Expected resonances expression in CDNF"))?;

        let first_dim = Expr::from_rule(inner.next().context("Missing first_dim in CDNF")?)
            .context("Failed to build first_dim expression in CDNF")?
            .ok_or_else(|| anyhow::anyhow!("Expected first_dim expression in CDNF"))?;

        let n_res = Expr::from_rule(inner.next().context("Missing n_res in CDNF")?)
            .context("Failed to build n_res expression in CDNF")?
            .ok_or_else(|| anyhow::anyhow!("Expected n_res expression in CDNF"))?;

        let result = Expr::from_rule(inner.next().context("Missing result in CDNF")?)
            .context("Failed to build result expression in CDNF")?
            .ok_or_else(|| anyhow::anyhow!("Expected result expression in CDNF"))?;

        Ok(Some(CdnfStatement {
            input,
            tune1,
            tune2,
            tune3,
            resonances,
            first_dim,
            n_res,
            result,
        }))
    }
}

impl Transpile for CdnfStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        let mut requested_variables = BTreeSet::new();

        let input_output = self
            .input
            .transpile(context)
            .map_err(|e| add_context_to_all(e, "...while transpiling input in CDNF".to_string()))?;
        requested_variables.extend(input_output.requested_variables.iter().cloned());

        let t1_output = self
            .tune1
            .transpile(context)
            .map_err(|e| add_context_to_all(e, "...while transpiling tune1 in CDNF".to_string()))?;
        requested_variables.extend(t1_output.requested_variables.iter().cloned());

        let t2_output = self
            .tune2
            .transpile(context)
            .map_err(|e| add_context_to_all(e, "...while transpiling tune2 in CDNF".to_string()))?;
        requested_variables.extend(t2_output.requested_variables.iter().cloned());

        let t3_output = self
            .tune3
            .transpile(context)
            .map_err(|e| add_context_to_all(e, "...while transpiling tune3 in CDNF".to_string()))?;
        requested_variables.extend(t3_output.requested_variables.iter().cloned());

        let res_output = self.resonances.transpile(context).map_err(|e| {
            add_context_to_all(e, "...while transpiling resonances in CDNF".to_string())
        })?;
        requested_variables.extend(res_output.requested_variables.iter().cloned());

        let dims_output = self.first_dim.transpile(context).map_err(|e| {
            add_context_to_all(e, "...while transpiling first_dim in CDNF".to_string())
        })?;
        requested_variables.extend(dims_output.requested_variables.iter().cloned());

        let nres_output = self
            .n_res
            .transpile(context)
            .map_err(|e| add_context_to_all(e, "...while transpiling n_res in CDNF".to_string()))?;
        requested_variables.extend(nres_output.requested_variables.iter().cloned());

        let result_output = self.result.transpile(context).map_err(|e| {
            add_context_to_all(e, "...while transpiling result in CDNF".to_string())
        })?;
        requested_variables.extend(result_output.requested_variables.iter().cloned());

        let result_ref = result_output.as_mut_ref();

        let serialization = format!(
            "rosy_lib::core::da_ops::rosy_cdnf({}, {}, {}, {}, {}, {}, {}, {})?;",
            input_output.as_ref(),
            t1_output.as_value(),
            t2_output.as_value(),
            t3_output.as_value(),
            res_output.as_ref(),
            dims_output.as_value(),
            nres_output.as_value(),
            result_ref,
        );

        Ok(TranspilationOutput {
            serialization,
            requested_variables,
            ..Default::default()
        })
    }
}

impl TranspileableStatement for CdnfStatement {
    // The output cell holds a DA (an ANY cell in COSY syntax), so an
    // untyped destination is not left a real that silently drops it.
    fn wire_inference_edges(
        &self,
        resolver: &mut crate::resolve::TypeResolver,
        ctx: &mut crate::resolve::ScopeContext,
        _source_location: crate::program::statements::SourceLocation,
    ) -> Option<Result<()>> {
        super::wire_da_result_cell(&self.result, resolver, ctx, "CDNF");
        Some(Ok(()))
    }
}
