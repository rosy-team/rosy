//! # COULSUM
//!
//! The Coulomb sum of a Taylor integrator for charged particles.
//!
//! For particle `i` of `n`, adds up `n_k (r_i - r_k) / |r_i - r_k|^3` over
//! every other particle `k`, each coordinate a series in time, measuring
//! distance in the rest frame of the beam's velocity `W = (wx, wy, wz)`.
//! The result is bit for bit what the same loop written with series
//! operators gives; see `rosy_lib::coulsum` and `docs/distributed-storage.md`.
//!
//! ## Syntax
//!
//! ```text
//! COULSUM y mq i n wx wy wz want phi radii;
//! ```
//!
//! ## Arguments
//!
//! 1. `y` (array of DA or cells, read): particle `p`'s six series, at
//!    `y(6(p-1)+1)` to `y(6(p-1)+6)`: position, then momentum
//! 2. `mq` (array of reals or cells, read): particle `p`'s charge factor, at `mq(2p)`
//! 3. `i` (RE, read): the particle the sum is for
//! 4. `n` (RE, read): how many particles there are
//! 5. `wx` (RE, read): the x component of the beam's common velocity, as `W = γβ`
//! 6. `wy` (RE, read): its y component
//! 7. `wz` (RE, read): its z component
//! 8. `want` (RE, read): nonzero to fill `radii`
//! 9. `phi` (array of DA or cells, written): the three sums go to
//!    `phi(6(i-1)+4)` to `phi(6(i-1)+6)`; other cells are left alone
//! 10. `radii` (VE, written when `want` is nonzero): one convergence-radius
//!     estimate per pair, in `k` order (needs order 2 or more)
//!
//! ## Example
//!
//! ```text
#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/constructs/statements/math/coulsum_untyped.fox"))]
//! ```

use anyhow::{Error, Result};
use std::collections::BTreeSet;

use crate::{
    ast::*,
    program::{
        expressions::core::variable_identifier::VariableIdentifier,
        statements::{
            SourceLocation,
            core::variable_args::{ArgUse, infer_written, mutable_places, variables},
        },
    },
    resolve::{ScopeContext, TypeResolver},
    transpile::*,
};

/// `COULSUM`: see the [module documentation](self).
#[derive(Debug)]
pub struct CoulsumStatement {
    /// Every particle's six series.
    pub y: VariableIdentifier,
    /// Every particle's charge factor, at `mq(2p)`.
    pub mq: VariableIdentifier,
    /// The particle the sum is for.
    pub i: VariableIdentifier,
    /// How many particles there are.
    pub n: VariableIdentifier,
    /// The x component of the beam's common velocity.
    pub wx: VariableIdentifier,
    /// Its y component.
    pub wy: VariableIdentifier,
    /// Its z component.
    pub wz: VariableIdentifier,
    /// Nonzero to fill `radii`.
    pub want: VariableIdentifier,
    /// Where the three sums go.
    pub phi: VariableIdentifier,
    /// One convergence-radius estimate per pair.
    pub radii: VariableIdentifier,
}

impl CoulsumStatement {
    /// Each argument, and what COULSUM does with it.
    fn args(&self) -> [(&VariableIdentifier, ArgUse); 10] {
        [
            (&self.y, ArgUse::Reads),
            (&self.mq, ArgUse::Reads),
            (&self.i, ArgUse::Reads),
            (&self.n, ArgUse::Reads),
            (&self.wx, ArgUse::Reads),
            (&self.wy, ArgUse::Reads),
            (&self.wz, ArgUse::Reads),
            (&self.want, ArgUse::Reads),
            (&self.phi, ArgUse::Cells),
            (&self.radii, ArgUse::WritesList),
        ]
    }
}

impl FromRule for CoulsumStatement {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>> {
        let [y, mq, i, n, wx, wy, wz, want, phi, radii] = variables(
            pair,
            Rule::coulsum,
            "COULSUM",
            ["y", "mq", "i", "n", "wx", "wy", "wz", "want", "phi", "radii"],
        )?;
        Ok(Some(CoulsumStatement { y, mq, i, n, wx, wy, wz, want, phi, radii }))
    }
}

impl Transpile for CoulsumStatement {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        let mut requested_variables = BTreeSet::new();
        let places = mutable_places(
            "COULSUM",
            self.args().map(|(arg, _)| arg),
            context,
            &mut requested_variables,
        )?;
        let [y, mq, i, n, wx, wy, wz, want, phi, radii] =
            <[String; 10]>::try_from(places).expect("one place per argument");
        // Reals are read first, so no borrow of them is alive in the call.
        let real = |place: &str| format!("rosy_lib::rosy_as_f64(&*({place}))");
        let serialization = format!(
            "{{ let (__i, __n, __w, __want) = ({}, {}, [{}, {}, {}], {}); rosy_lib::coulsum(&*({y}), &*({mq}), __i, __n, __w, __want, {phi}, {radii}).context(\"...in COULSUM\")?; }}",
            real(&i), real(&n), real(&wx), real(&wy), real(&wz), real(&want),
        );
        Ok(TranspilationOutput {
            serialization,
            requested_variables,
            ..Default::default()
        })
    }
}

impl TranspileableStatement for CoulsumStatement {
    /// `radii`, if nothing else types it, is a list of reals.
    fn wire_inference_edges(
        &self,
        resolver: &mut TypeResolver,
        ctx: &mut ScopeContext,
        source_location: SourceLocation,
    ) -> Option<Result<()>> {
        Some(infer_written("COULSUM", &self.args(), resolver, ctx, source_location))
    }
}
