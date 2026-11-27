//! # LINV Runtime Helper
//!
//! Inverts a quadratic matrix using Gaussian elimination with partial pivoting.
//!
//! ## Arguments
//! - `matrix`: input matrix as `Vec<Vec<f64>>` (row-major)
//! - `n`: number of actual entries (dimension)
//! - `alloc_dim`: allocation dimension (used for indexing into the padded matrix)
//!
//! ## Returns
//! `(inverse: Vec<Vec<f64>>, error_flag: f64)`. Only the leading `n x n` block of
//! the inverse is meaningful; the LINV statement writes just that block
//! ([`crate::rosy_store_re_block`]), as COSY leaves the rest of the array alone.
//! where `error_flag` is `0.0` on success and `132.0` if the matrix is singular.

use anyhow::Result;

/// Invert an `n x n` submatrix of `matrix` (which may be allocated as `alloc_dim x alloc_dim`).
///
/// Returns `(inverse, error_flag)` where `error_flag` is `0.0` on success or `132.0` if singular.
pub fn rosy_linv(
    matrix: &impl crate::AsReMat,
    n: impl crate::IntoF64,
    alloc_dim: impl crate::IntoF64,
) -> Result<(Vec<Vec<f64>>, f64)> {
    let matrix = matrix.to_re_mat();
    let n = crate::rosy_as_usize(&n.into_f64());
    let alloc_dim = crate::rosy_as_usize(&alloc_dim.into_f64());
    // Build augmented matrix [A | I] of size n x 2n
    let mut aug: Vec<Vec<f64>> = (0..n)
        .map(|i| {
            let mut row = Vec::with_capacity(2 * n);
            for j in 0..n {
                let val = if i < matrix.len() && j < matrix[i].len() {
                    matrix[i][j]
                } else {
                    0.0
                };
                row.push(val);
            }
            for j in 0..n {
                row.push(if i == j { 1.0 } else { 0.0 });
            }
            row
        })
        .collect();

    // Zero pivots are rounding-level remainders of what was cancelled into
    // them (see ldet::pivot_is_zero); `mag` tracks that size per entry. An
    // absolute threshold called a well-conditioned matrix scaled by 1e-13
    // singular.
    let mut mag: Vec<Vec<f64>> = aug
        .iter()
        .map(|r| r.iter().map(|x| x.abs()).collect())
        .collect();

    // Forward elimination with partial pivoting
    for col in 0..n {
        // Find pivot row
        let mut max_row = col;
        let mut max_val = aug[col][col].abs();
        for row in (col + 1)..n {
            if aug[row][col].abs() > max_val {
                max_val = aug[row][col].abs();
                max_row = row;
            }
        }

        // Swap rows
        if max_row != col {
            aug.swap(col, max_row);
            mag.swap(col, max_row);
        }

        let pivot = aug[col][col];
        if super::ldet::pivot_is_zero(pivot, mag[col][col], n) {
            // Singular matrix. COSY 10.2 hands back the unit matrix with
            // error 132.
            let mut inv = vec![vec![0.0; alloc_dim.max(n)]; alloc_dim.max(n)];
            for (i, row) in inv.iter_mut().enumerate().take(n) {
                row[i] = 1.0;
            }
            return Ok((inv, 132.0));
        }

        // Scale pivot row
        let pivot_inv = 1.0 / pivot;
        for j in 0..(2 * n) {
            aug[col][j] *= pivot_inv;
            mag[col][j] *= pivot_inv.abs();
        }

        // Eliminate column
        for row in 0..n {
            if row == col {
                continue;
            }
            let factor = aug[row][col];
            if factor == 0.0 {
                continue;
            }
            for j in 0..(2 * n) {
                let subtract = factor * aug[col][j];
                aug[row][j] -= subtract;
                mag[row][j] = mag[row][j].max(factor.abs() * mag[col][j]);
            }
        }
    }

    // Extract the inverse from the right half of the augmented matrix
    // Result is allocated as alloc_dim x alloc_dim (zero-padded beyond n)
    let mut inv = vec![vec![0.0_f64; alloc_dim.max(n)]; alloc_dim.max(n)];
    for i in 0..n {
        for j in 0..n {
            inv[i][j] = aug[i][n + j];
        }
    }

    Ok((inv, 0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inverts_known_2x2() {
        let m = vec![vec![1.0, 2.0], vec![3.0, 4.0]];
        let (inv, err) = rosy_linv(&m, 2.0, 2.0).unwrap();
        assert_eq!(err, 0.0);
        assert!((inv[0][0] + 2.0).abs() < 1e-9);
        assert!((inv[0][1] - 1.0).abs() < 1e-9);
        assert!((inv[1][0] - 1.5).abs() < 1e-9);
        assert!((inv[1][1] + 0.5).abs() < 1e-9);
    }

    // rosy-team/rosy#123 finding 35. M = s*[[4,7,2],[3,6,1],[2,5,3]] is
    // perfectly conditioned at any s; inverse (1,1) = (13/9)/s by hand
    // (COSY 10.2: 14444444444444.45 at s = 1e-13).
    #[test]
    fn scaled_matrix_is_not_singular() {
        for s in [1e-13, 1e-20, 1e20] {
            let m: Vec<Vec<f64>> = [[4.0, 7.0, 2.0], [3.0, 6.0, 1.0], [2.0, 5.0, 3.0]]
                .iter()
                .map(|r| r.iter().map(|x| x * s).collect())
                .collect();
            let (inv, err) = rosy_linv(&m, 3.0, 3.0).unwrap();
            assert_eq!(err, 0.0, "s = {s}");
            let want = 13.0 / 9.0 / s;
            assert!((inv[0][0] - want).abs() < 1e-12 * want.abs(), "s = {s}");
        }
    }

    // Row 3 = row 1 + row 2. Elimination with these pivots leaves a pivot
    // of rounding size (not exactly 0); it must still count as zero, as in
    // COSY 10.2 (error 132, unit matrix back).
    #[test]
    fn rounding_size_pivot_is_singular() {
        for s in [1.0, 1e-16, 1e16] {
            let m: Vec<Vec<f64>> = [[4.0, 7.0, 2.0], [3.0, 6.0, 1.0], [7.0, 13.0, 3.0]]
                .iter()
                .map(|r| r.iter().map(|x| x * s).collect())
                .collect();
            let (inv, err) = rosy_linv(&m, 3.0, 3.0).unwrap();
            assert_eq!(err, 132.0, "s = {s}");
            assert_eq!(inv[0][0], 1.0);
            assert_eq!(inv[0][1], 0.0);
            assert_eq!(
                crate::core::ldet::rosy_ldet(&m, 3.0, 3.0).unwrap(),
                0.0,
                "s = {s}"
            );
        }
    }

    // The zero-pivot rule (ldet::pivot_is_zero): a pivot is zero when it
    // is a rounding-level remainder (<= 4 n EPSILON) of the numbers
    // cancelled into it. [[1,1],[1,1+d]] leaves the pivot d after
    // cancelling numbers of size 1: d = 2^-50 (4 EPSILON) is at rounding
    // level, so singular (LINV 132, LDET 0); d = 2^-47 (32 EPSILON) is a
    // real pivot, inverse (1,1) = (1+d)/d = 2^47 + 1 exactly, det = d.
    // A small pivot that no cancellation produced is kept: diag(1, 1e-15)
    // inverts (COSY 10.2: 999999999999999.9 and det 1e-15).
    #[test]
    fn pivot_zero_only_at_rounding_level_of_what_cancelled() {
        let near = |d: f64| vec![vec![1.0, 1.0], vec![1.0, 1.0 + d]];
        let (inv, err) = rosy_linv(&near(2f64.powi(-50)), 2.0, 2.0).unwrap();
        assert_eq!(err, 132.0);
        assert_eq!(inv[1][1], 1.0);
        assert_eq!(
            crate::core::ldet::rosy_ldet(&near(2f64.powi(-50)), 2.0, 2.0).unwrap(),
            0.0
        );
        let (inv, err) = rosy_linv(&near(2f64.powi(-47)), 2.0, 2.0).unwrap();
        assert_eq!(err, 0.0);
        assert_eq!(inv[0][0], 2f64.powi(47) + 1.0);
        assert_eq!(
            crate::core::ldet::rosy_ldet(&near(2f64.powi(-47)), 2.0, 2.0).unwrap(),
            2f64.powi(-47)
        );
        let diag = vec![vec![1.0, 0.0], vec![0.0, 1e-15]];
        let (inv, err) = rosy_linv(&diag, 2.0, 2.0).unwrap();
        assert_eq!(err, 0.0);
        assert_eq!(inv[1][1], 1.0 / 1e-15); // 999999999999999.9, as COSY prints
        assert_eq!(
            crate::core::ldet::rosy_ldet(&diag, 2.0, 2.0).unwrap(),
            1e-15
        );
    }

    #[test]
    fn identity_is_not_singular() {
        let m = vec![vec![1.0, 0.0], vec![0.0, 1.0]];
        let (inv, err) = rosy_linv(&m, 2.0, 2.0).unwrap();
        assert_eq!(err, 0.0);
        assert!((inv[0][0] - 1.0).abs() < 1e-12);
        assert!((inv[1][1] - 1.0).abs() < 1e-12);
    }
}
