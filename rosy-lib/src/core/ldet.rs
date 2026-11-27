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

    // A pivot counts as zero relative to the size of the entries, so a
    // well-conditioned matrix at any scale (1e-20 or 1e20) keeps its
    // determinant; COSY 10.2 does the same for LDET.
    let tol = pivot_tolerance(&a, n);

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
            sign = -sign;
        }

        let pivot = a[col][col];
        if pivot.abs() <= tol {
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
            }
        }
    }

    Ok(det * sign)
}

/// Largest pivot that counts as zero in LDET/LINV: a multiple of the
/// rounding error of elimination (`n` steps of relative error
/// `f64::EPSILON`) on entries of size `max |a_ij|`. An all-zero matrix
/// gives 0, so every pivot of it is zero.
pub(crate) fn pivot_tolerance(a: &[Vec<f64>], n: usize) -> f64 {
    let scale = a
        .iter()
        .take(n)
        .flat_map(|row| row.iter().take(n))
        .fold(0.0f64, |m, &x| m.max(x.abs()));
    16.0 * n as f64 * f64::EPSILON * scale
}
