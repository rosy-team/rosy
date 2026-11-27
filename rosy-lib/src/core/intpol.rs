//! # INTPOL Runtime Helper
//!
//! `INTPOL A N;` fills the array `A` with the coefficients of COSY's
//! interpolating polynomial of order `N`: the odd polynomial
//!
//! ```text
//! P(x) = a_1 x + a_3 x^3 + ... + a_{2N+1} x^{2N+1}
//! ```
//!
//! with `P(1) = 1` and `P^(i)(1) = 0` for `i = 1..N`. Being odd, it also has
//! `P(-1) = -1` and the same flat derivatives at `-1`, so it rises smoothly
//! from -1 to 1 on [-1, 1].
//!
//! ## Derivation
//!
//! `P'` is even, of degree `2N`, and has a zero of order `N` at both `x = 1`
//! and `x = -1`, so `P'(x) = K (1 - x^2)^N`. Integrating from 0 (P is odd, so
//! `P(0) = 0`) and expanding the binomial:
//!
//! ```text
//! P(x) = K * sum_{k=0..N} (-1)^k C(N,k) x^(2k+1) / (2k+1)
//! ```
//!
//! `P(1) = 1` fixes `K = 1 / int_0^1 (1-t^2)^N dt = (2N+1) C(2N,N) / 4^N`.
//! So the coefficient of `x^(2k+1)` is
//!
//! ```text
//! a_{2k+1} = (-1)^k (2N+1) C(2N,N) C(N,k) / ((2k+1) 4^N)
//! ```
//!
//! For N <= 10 the numerator divided by `2k+1` is an integer below 2^53, so
//! every coefficient is computed exactly (a division by a power of two).
//! N = 3 gives 2.1875, -2.1875, 1.3125, -0.3125.
//!
//! ## Layout (COSY's)
//!
//! `A(1)` holds the coefficient of `x^0`, `A(i)` that of `x^(i-1)`, so the
//! polynomial takes `2N+2` entries; the even ones are 0. Entries past `2N+2`
//! are left as they are. COSY truncates `N` to an integer and stops with
//! `ORDER IS OUT OF BOUND` unless `1 <= N <= 10`, and with `ARRAY HAS
//! INSUFFICIENT LENGTH` when the array is shorter than `2N+2`. An array
//! declared without a size (length 0, Rosy's `VARIABLE (VE) C;`) grows.

use anyhow::{Result, bail};

use crate::RosyValue;

/// The highest order COSY's INTPOL accepts.
pub const INTPOL_MAX_ORDER: usize = 10;

/// The `2N+2` coefficients of COSY's order-`N` interpolating polynomial,
/// constant term first. `n` is truncated to an integer, like COSY.
pub fn intpol_coefficients(n: f64) -> Result<Vec<f64>> {
    let order = n.trunc();
    if !(1.0..=INTPOL_MAX_ORDER as f64).contains(&order) {
        bail!(
            "INTPOL: order is out of bound: order {n}, bound {INTPOL_MAX_ORDER} (must be 1..{INTPOL_MAX_ORDER})"
        );
    }
    let n = order as u64;
    let binom = |a: u64, b: u64| -> u64 { (0..b).fold(1u64, |acc, i| acc * (a - i) / (i + 1)) };
    let scale = (2 * n + 1) * binom(2 * n, n);
    let denom = 4f64.powi(n as i32);
    let mut c = vec![0.0; 2 * n as usize + 2];
    for k in 0..=n {
        let num = scale * binom(n, k);
        debug_assert_eq!(num % (2 * k + 1), 0);
        let mag = (num / (2 * k + 1)) as f64 / denom;
        c[2 * k as usize + 1] = if k % 2 == 0 { mag } else { -mag };
    }
    Ok(c)
}

/// An array INTPOL can write into: a typed array of reals, or an ANY cell.
pub trait IntpolDst {
    fn store_intpol(&mut self, coeffs: &[f64]) -> Result<()>;
}

fn check_len(len: usize, need: usize) -> Result<bool> {
    // Length 0: an array declared without a size, which grows.
    if len == 0 {
        return Ok(true);
    }
    if len < need {
        bail!("INTPOL: array has insufficient length: {len} entries, the polynomial needs {need}");
    }
    Ok(false)
}

impl IntpolDst for Vec<f64> {
    fn store_intpol(&mut self, coeffs: &[f64]) -> Result<()> {
        if check_len(self.len(), coeffs.len())? {
            self.resize(coeffs.len(), 0.0);
        }
        self[..coeffs.len()].copy_from_slice(coeffs);
        Ok(())
    }
}

impl IntpolDst for Vec<RosyValue> {
    fn store_intpol(&mut self, coeffs: &[f64]) -> Result<()> {
        if check_len(self.len(), coeffs.len())? {
            self.resize(coeffs.len(), RosyValue::RE(0.0));
        }
        for (cell, &c) in self.iter_mut().zip(coeffs) {
            *cell = RosyValue::RE(c);
        }
        Ok(())
    }
}

impl IntpolDst for RosyValue {
    fn store_intpol(&mut self, coeffs: &[f64]) -> Result<()> {
        match self {
            RosyValue::Arr(cells) => cells.store_intpol(coeffs),
            RosyValue::VE(xs) => xs.store_intpol(coeffs),
            other => bail!(
                "INTPOL: first argument is not an array ({})",
                other.kind_name()
            ),
        }
    }
}

/// `INTPOL dest n;`
pub fn rosy_intpol(dest: &mut impl IntpolDst, n: f64) -> Result<()> {
    dest.store_intpol(&intpol_coefficients(n)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Values by hand from the formula in the module comment, and checked
    /// against Intel COSY 10.2 (probe fx_runtime_intpol, N = 1..5 and 10).
    #[test]
    fn coefficients_by_hand() {
        assert_eq!(intpol_coefficients(1.0).unwrap(), [0.0, 1.5, 0.0, -0.5]);
        assert_eq!(
            intpol_coefficients(3.0).unwrap(),
            [0.0, 2.1875, 0.0, -2.1875, 0.0, 1.3125, 0.0, -0.3125]
        );
        // N = 10: K = 21 C(20,10) / 4^10, last = K / 21.
        let c = intpol_coefficients(10.0).unwrap();
        assert_eq!(c.len(), 22);
        assert_eq!(c[1], 3879876.0 / 1048576.0);
        assert_eq!(c[21], 184756.0 / 1048576.0);
    }

    /// P(1) = 1, P^(i)(1) = 0 for i = 1..N, P odd, for every allowed N.
    #[test]
    fn conditions_hold_for_every_order() {
        for n in 1..=10usize {
            let c = intpol_coefficients(n as f64).unwrap();
            assert_eq!(c.len(), 2 * n + 2);
            // i-th derivative at 1: sum_j c_j * j!/(j-i)!
            for i in 0..=n {
                let d: f64 = (i..c.len())
                    .map(|j| c[j] * ((j - i + 1)..=j).map(|f| f as f64).product::<f64>())
                    .sum();
                let want = if i == 0 { 1.0 } else { 0.0 };
                assert!((d - want).abs() < 1e-9, "N={n} derivative {i}: {d}");
            }
            assert!(c.iter().step_by(2).all(|&x| x == 0.0));
        }
    }

    #[test]
    fn order_is_truncated_like_cosy() {
        assert_eq!(
            intpol_coefficients(2.6).unwrap(),
            intpol_coefficients(2.0).unwrap()
        );
        assert_eq!(intpol_coefficients(10.9).unwrap().len(), 22);
    }

    /// COSY: `$$$ ERROR IN INTPOL, ORDER IS OUT OF BOUND / ORDER, BOUND = 0, 10`.
    #[test]
    fn order_out_of_bound_is_an_error() {
        for n in [0.0, 0.9, -1.0, 11.0, f64::NAN] {
            let e = intpol_coefficients(n).unwrap_err().to_string();
            assert!(e.contains("order is out of bound"), "{n}: {e}");
        }
    }

    /// COSY: `$$$ ERROR IN INTPOL, ARRAY HAS INSUFFICIENT LENGTH` for a
    /// 5-entry array and N = 2 (needs 6). Entries past 2N+2 are kept; an
    /// unsized (empty) array grows.
    #[test]
    fn array_length_rules() {
        let mut short = vec![9.0; 5];
        let e = rosy_intpol(&mut short, 2.0).unwrap_err().to_string();
        assert!(e.contains("insufficient length"), "{e}");
        assert_eq!(short, [9.0; 5]);

        let mut exact = vec![9.0; 6];
        rosy_intpol(&mut exact, 2.0).unwrap();
        assert_eq!(exact, [0.0, 1.875, 0.0, -1.25, 0.0, 0.375]);

        let mut long = vec![9.0; 8];
        rosy_intpol(&mut long, 1.0).unwrap();
        assert_eq!(long, [0.0, 1.5, 0.0, -0.5, 9.0, 9.0, 9.0, 9.0]);

        let mut empty: Vec<f64> = Vec::new();
        rosy_intpol(&mut empty, 1.0).unwrap();
        assert_eq!(empty, [0.0, 1.5, 0.0, -0.5]);

        let mut cells = RosyValue::Arr(vec![RosyValue::RE(9.0); 3]);
        assert!(rosy_intpol(&mut cells, 1.0).is_err());
        let mut scalar = RosyValue::RE(1.0);
        assert!(rosy_intpol(&mut scalar, 1.0).is_err());
    }
}
