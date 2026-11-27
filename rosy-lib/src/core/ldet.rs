//! LDET - Matrix determinant computation.
//!
//! Computes the determinant of an n×n matrix using LU decomposition
//! with partial pivoting. The matrix is stored as a `Vec<Vec<f64>>`.

use anyhow::{Result, bail};

/// Compute the determinant of an n×n matrix using LU decomposition
/// with partial pivoting.
///
/// Arguments:
/// - `matrix`: the input matrix (`Vec<Vec<f64>>`), allocation dimension × allocation dimension
/// - `n`: number of actual rows/columns to use
/// - `alloc_dim`: allocation dimension (used for indexing, 1-based in COSY convention)
/// - `det`: output determinant value (written in-place)
pub fn rosy_ldet(
    matrix: &impl crate::AsReMat,
    n: impl crate::IntoF64,
    _alloc_dim: impl crate::IntoF64,
) -> Result<f64> {
    let matrix = matrix.to_re_mat();
    let n = crate::rosy_as_usize(&n.into_f64());
    let _alloc_dim = crate::rosy_as_usize(&_alloc_dim.into_f64());
    if n == 0 {
        return Ok(1.0);
    }
    if matrix.len() < n {
        bail!(
            "LDET: matrix has fewer rows ({}) than n ({})",
            matrix.len(),
            n
        );
    }
    for row in matrix.iter().take(n) {
        if row.len() < n {
            bail!(
                "LDET: matrix row has fewer columns ({}) than n ({})",
                row.len(),
                n
            );
        }
    }

    // Copy the relevant submatrix into a working buffer
    let mut a: Vec<Vec<f64>> = (0..n).map(|i| matrix[i][..n].to_vec()).collect();

    // `mag[i][j]` bounds the size of the numbers that went into a[i][j];
    // a pivot that is a rounding-level remainder of them counts as zero
    // (see pivot_is_zero). No absolute threshold: a matrix at any scale
    // keeps its determinant.
    let mut mag: Vec<Vec<f64>> = a
        .iter()
        .map(|r| r.iter().map(|x| x.abs()).collect())
        .collect();

    let mut det = 1.0f64;
    let mut sign = 1.0f64;

    for col in 0..n {
        // Find pivot row (largest absolute value in column)
        let mut max_row = col;
        let mut max_val = a[col][col].abs();
        for row in (col + 1)..n {
            let v = a[row][col].abs();
            if v > max_val {
                max_val = v;
                max_row = row;
            }
        }

        // Swap rows if necessary
        if max_row != col {
            a.swap(col, max_row);
            mag.swap(col, max_row);
            sign = -sign;
        }

        let pivot = a[col][col];
        if pivot_is_zero(pivot, mag[col][col], n) {
            // Singular matrix — determinant is zero
            return Ok(0.0);
        }

        det *= pivot;

        // Eliminate below the pivot
        for row in (col + 1)..n {
            let factor = a[row][col] / pivot;
            for c in col..n {
                let v = a[col][c];
                a[row][c] -= factor * v;
                mag[row][c] = mag[row][c].max(factor.abs() * mag[col][c]);
            }
        }
    }

    Ok(det * sign)
}

/// LDET/LINV: a pivot is zero when it is what is left after cancelling
/// numbers of size `mag`, to within the rounding of `n` elimination steps
/// (`4 n f64::EPSILON mag`). Dependent rows leave such a remainder (row
/// 3 = row 1 + row 2 gives about 2 EPSILON times its operands), while a
/// small pivot that no cancellation produced, like the 1e-15 of
/// diag(1, 1e-15), is kept (COSY 10.2 inverts that too).
pub(crate) fn pivot_is_zero(pivot: f64, mag: f64, n: usize) -> bool {
    pivot.abs() <= 4.0 * n as f64 * f64::EPSILON * mag
}
