//! Taylor series implementation for differential algebra.
//!
//! This module provides DA (real) and CD (complex) differential algebra types
//! for automatic differentiation and polynomial manipulation in beam physics simulations.

pub mod compose;
pub mod config;
pub mod cosy_numbering;
pub mod da;
pub mod horner;
pub mod monomial;
pub mod scratch;

pub use config::{
    TaylorConfig, TaylorRuntime, cleanup_taylor, dump_addressing_arrays, get_config, get_runtime,
    init_taylor, reset_globals, rosy_danotw, set_epsilon, set_filter_da, set_truncation_order,
    set_weight_vector,
};
pub use da::DACoefficient;
pub use horner::FixedMultiplier;
pub use monomial::{Monomial, cosy_display_rank, enumerate_monomials};
pub use scratch::{DEFAULT_SCRLEN, rosy_scrlen, scratch_reserve};

// Core generic differential algebra type
use num_complex::Complex64;

/// Real differential algebra (f64 coefficients) - traditional DA
pub type DA = da::DA<f64>;

/// Complex differential algebra (Complex64 coefficients) - replaces CD
pub type CD = da::DA<Complex64>;

/// Maximum number of variables supported.
///
/// Set to 16 to handle typical beam physics cases:
/// - 6D phase space (x, px, y, py, z, pz)
/// - Additional coupling/parameter variables
pub const MAX_VARS: usize = 6;

/// DAEPS before the program's first DAINI: COSY's `DATA EPS / 1.D-20 /`.
pub const DEFAULT_EPSILON: f64 = 1e-20;

/// DAEPS from the program's first DAINI on, until a DAEPS statement: the
/// value COSY's DAINI sets. DAINI calls INRNDO once (mpi_dafox.f), which
/// finds the floating point error EPSM as the smallest power of two that
/// still changes 1 when added to it and sets `EPS = EPSM*1.D-4`. Intel COSY
/// 10.2 does that loop in x87 extended precision, so EPSM = 2^-63, not the
/// 2^-52 of a double: DAEPSM reads back exactly 1E-4/2^63 =
/// 1.0842021724855045e-23 after DAINI, over a DAEPS given before it (probes
/// fx_conv_eps1/eps2.fox: `(E*2^63-1E-4)` is 0, 8.6E-23*x survives a copy).
/// Rosy used 1E-20 throughout, so it dropped terms COSY keeps
/// (a follow-up to rosy-team/rosy#123).
pub const DAINI_EPSILON: f64 = 1e-4 / 9_223_372_036_854_775_808.0;
