//! DAREA, DAPEW, DAPEE, DAPEA, DAPEP, DAEST — DA power expansion and file I/O routines.
//!
//! - **DAREA**: Read a single DA vector from a file unit.
//! - **DAPEW**: Print DA terms filtered by variable index and order.
//! - **DAPEE**: Extract DA coefficient by TRANSPORT notation id.
//! - **DAPEA**: Extract DA coefficient by explicit exponent array.
//! - **DAPEP**: Extract parameter-dependent component of a DA.
//! - **DAEST**: Estimate the size (summation norm) of j-th order terms.

use anyhow::{Context, Result, bail};

use crate::core::display::{build_exp_str, da_dash_line, display_da_coeff};
use crate::taylor::cosy_display_rank;
use crate::taylor::Monomial;
use crate::taylor::{DA, MAX_VARS, get_runtime};

// ============================================================================
// Helpers
// ============================================================================

/// Decode a COSY TRANSPORT id to exponents.
///
/// Each decimal digit is a 1-based variable index; 0 is padding.
/// Counts of digit d become the exponent of variable d.
/// - `id = 2`    → x₂  (linear; `DAPEE M(I) J` with J=2)
/// - `id = 10`   → x₁
/// - `id = 12`   → x₁ x₂
/// - `id = 222`  → x₂³  (`MA(1,222)` octupole-in-angle)
fn decode_transport_id(id: u64) -> [u8; MAX_VARS] {
    let mut exponents = [0u8; MAX_VARS];
    if id == 0 {
        return exponents;
    }
    let mut n = id;
    while n > 0 {
        let d = (n % 10) as usize;
        n /= 10;
        if d >= 1 && d <= MAX_VARS {
            exponents[d - 1] = exponents[d - 1].saturating_add(1);
        }
    }
    exponents
}

// ============================================================================
// DAREA
// ============================================================================

/// Read a single DA vector from a file unit.
///
/// Reads the layout `WRITE` produces for a DA, as COSY's DAREA does:
///
/// ```text
///      I  COEFFICIENT            ORDER EXPONENTS
///      1  -.5000000000000000       0   0 0
///      2   2.000000000000000       1   1 0
///      -----------------------------------
/// ```
///
/// (or `ALL COMPONENTS ZERO` for a zero DA). Each row is the term number,
/// the coefficient, the order and one exponent per variable. Like COSY,
/// a block in DAPRV's layout reads as the zero DA.
///
/// Arguments:
/// - `unit`: unit number to read from
/// - `da`: DA array — element 0 is overwritten with the data read
/// - `num_vars`: number of independent variables
pub fn rosy_darea(
    unit: impl crate::AsF64,
    da: &mut impl crate::AsDaDst,
    num_vars: impl crate::IntoF64,
) -> Result<()> {
    use crate::core::file_io::rosy_read_from_unit;
    let unit = crate::rosy_as_u64(&unit);
    let num_vars = crate::rosy_as_usize(&num_vars.into_f64());
    let mut out = da.load_da_vec();

    // Ensure the output array has at least one element and is zeroed
    while out.is_empty() {
        out.push(DA::zero());
    }
    out[0] = DA::zero();

    let nv = num_vars.min(MAX_VARS);
    let parse_coeff = |tok: &str| -> f64 {
        tok.parse().unwrap_or_else(|_| {
            crate::strict::lossy(|| format!("DA coefficient {tok:?} read as 0"));
            0.0
        })
    };
    let parse_exp = |tok: &str| -> u8 {
        tok.parse().unwrap_or_else(|_| {
            crate::strict::lossy(|| format!("DA exponent {tok:?} read as 0"));
            0
        })
    };

    // Rows count only after WRITE's header line. COSY 10.2 reads nothing
    // from a block in DAPRV's layout (DAPRV then DAREA gives the zero DA),
    // and so does Rosy now.
    let mut in_block = false;
    loop {
        let line = rosy_read_from_unit(unit).context("Failed to read data line in DAREA")?;
        let trimmed = line.trim();

        // Separator line ends the block
        if trimmed.chars().all(|c| c == '-') && !trimmed.is_empty() {
            break;
        }
        if trimmed.contains("COEFFICIENT") {
            in_block = true;
            continue;
        }
        if !in_block {
            continue;
        }
        // I, coefficient, order, one exponent per variable. Any row WRITE
        // makes has at least four fields; shorter lines are not rows.
        let tokens: Vec<&str> = trimmed.split_whitespace().collect();
        if tokens.len() < 3 {
            continue;
        }
        let mut exponents = [0u8; MAX_VARS];
        for (i, tok) in tokens[3..].iter().enumerate().take(nv) {
            exponents[i] = parse_exp(tok);
        }
        let coeff = parse_coeff(tokens[1]);
        if coeff == 0.0 {
            continue;
        }
        out[0].set_coeff(Monomial::new(exponents), coeff);
    }
    da.store_da_vec(out);

    Ok(())
}

// ============================================================================
// DAPEW
// ============================================================================

/// DAPEW unit A I N: print the terms of A (element 0) whose power of x_I is
/// N, in COSY's layout (mpi_dafox.f SUBROUTINE DAPEW, matched byte for byte
/// against Intel COSY 10.2, probes fx_conv_pew*.fox):
///
/// - the header `(8X,A5,I4,A11,I5)`: `        ORDER   1  IN COLUMN    1`;
/// - the terms of total order N up to min(N + DANOT, the DAINI order), in
///   the order WRITE lists them, leaving out those below DAEPS (`ABS(C)
///   .LT.EPS`, as WRITE does); each row is WRITE's (`I6,2X,G22.16,I4,2X,
///   8(2I2,1X)`) with the exponent of x_I written as 0;
/// - the column header only once a term is written, then WRITE's dash
///   line; with no term, `ALL COMPONENTS ZERO` and a short dash line.
///
/// I and N are rounded (NINT). COSY reads past its exponent table for
/// I = 0; Rosy then filters on the total order N, as it did before.
pub fn rosy_dapew(
    unit: impl crate::AsF64,
    da: &impl crate::AsDaRef,
    var_i: impl crate::IntoF64,
    order_n: impl crate::IntoF64,
) -> Result<()> {
    let unit = crate::rosy_as_u64(&unit);
    let da = da.as_da_vec();
    let iia = var_i.into_f64().round() as i64;
    let ipos = order_n.into_f64().round() as i64;
    use crate::core::file_io::rosy_write_to_unit;

    if da.is_empty() {
        return Ok(());
    }

    let rt = get_runtime().context("DAPEW requires DA initialized")?;
    let num_vars = rt.config.num_vars;
    let eps = rt.config.epsilon;
    let top = (rt.config.max_order as i64 + ipos).min(rt.init_order as i64);

    let mut terms: Vec<(Monomial, f64)> = da[0]
        .coeffs_iter()
        .into_iter()
        .filter(|(m, c)| {
            let order = m.total_order as i64;
            let power = if iia == 0 {
                order
            } else if iia >= 1 && (iia as usize) <= num_vars.min(MAX_VARS) {
                m.exponents[iia as usize - 1] as i64
            } else {
                0
            };
            order >= ipos && order <= top && power == ipos && !(c.abs() < eps)
        })
        .collect();
    terms.sort_by_cached_key(|(m, _)| {
        (
            m.total_order,
            cosy_display_rank(&m.exponents, num_vars),
            m.exponents,
        )
    });

    let mut output = format!("        ORDER{ipos:>4}  IN COLUMN{iia:>5}\n");
    if terms.is_empty() {
        output.push_str("     ALL COMPONENTS ZERO \n     ------------------- \n");
    } else {
        output.push_str("     I  COEFFICIENT          ORDER EXPONENTS\n");
        for (idx, (m, c)) in terms.iter().enumerate() {
            // JJ(1..I-1), 0, JJ(I+1..NVMAX): the column asked for reads 0.
            let mut exps: Vec<u8> = (0..num_vars.min(MAX_VARS)).map(|k| m.exponents[k]).collect();
            if iia >= 1 {
                let i = iia as usize - 1;
                if i < exps.len() {
                    exps[i] = 0;
                } else {
                    exps.resize(i + 1, 0);
                }
            }
            output.push_str(&format!(
                "{:>6}  {}{:>4}  {}\n",
                idx + 1,
                display_da_coeff(*c),
                m.total_order,
                build_exp_str(&exps, exps.len()).trim_end()
            ));
        }
        output.push_str(&da_dash_line(terms.len(), num_vars));
        output.push('\n');
    }

    if unit == 6 {
        crate::output::write_stdout(&output);
    } else {
        for line in output.lines() {
            rosy_write_to_unit(unit, line)?;
        }
    }

    Ok(())
}

// ============================================================================
// DAPEE
// ============================================================================

/// Return the coefficient of a DA vector identified by a TRANSPORT notation id.
///
/// The id encodes variable exponents as decimal digits (leftmost = variable 1).
/// Example: `id = 133` → monomial x₁¹ · x₂³ · x₃³.
///
/// Arguments:
/// - `da`: DA array — operates on element 0
/// - `id`: TRANSPORT notation integer
/// - `result`: written with the extracted coefficient
pub fn rosy_dapee(
    da: &impl crate::AsDaRef,
    id: impl crate::AsF64,
    result: &mut impl crate::SetF64,
) -> Result<()> {
    let da = da.as_da_vec();
    let id = crate::rosy_as_u64(&id);
    if da.is_empty() {
        result.set_f64(0.0);
        return Ok(());
    }
    let exponents = decode_transport_id(id);
    let monomial = Monomial::new(exponents);
    result.set_f64(da[0].get_coeff(&monomial));
    Ok(())
}

#[cfg(test)]
mod transport_id_tests {
    use super::decode_transport_id;

    #[test]
    fn digits_are_variable_indices() {
        assert_eq!(decode_transport_id(1)[0], 1);
        assert_eq!(decode_transport_id(2)[1], 1);
        assert_eq!(decode_transport_id(10)[0], 1);
        assert_eq!(decode_transport_id(12)[0], 1);
        assert_eq!(decode_transport_id(12)[1], 1);
        assert_eq!(decode_transport_id(222)[1], 3);
        assert_eq!(decode_transport_id(1122)[0], 2);
        assert_eq!(decode_transport_id(1122)[1], 2);
    }
}

// ============================================================================
// DAPEA
// ============================================================================

/// Return the coefficient of a DA vector identified by an explicit exponent array.
///
/// Arguments:
/// - `da`: DA array — operates on element 0
/// - `exps`: array of exponents (RE values, cast to u8)
/// - `size`: number of exponents to use (at most MAX_VARS)
/// - `result`: written with the extracted coefficient
pub fn rosy_dapea(
    da: &impl crate::AsDaRef,
    exps: &impl crate::PolvalReSrc,
    size: impl crate::IntoF64,
    result: &mut impl crate::SetF64,
) -> Result<()> {
    let da = da.as_da_vec();
    let exps = exps.to_re_vec();
    let size = crate::rosy_as_usize(&size.into_f64());
    if da.is_empty() {
        result.set_f64(0.0);
        return Ok(());
    }
    let mut exponents = [0u8; MAX_VARS];
    for i in 0..size.min(MAX_VARS) {
        if i < exps.len() {
            exponents[i] = exps[i] as u8;
        }
    }
    let monomial = Monomial::new(exponents);
    result.set_f64(da[0].get_coeff(&monomial));
    Ok(())
}

// ============================================================================
// DAPEP
// ============================================================================

/// Extract a parameter-dependent component from a DA vector.
///
/// Collects all terms whose first `m` variable exponents match the pattern
/// encoded by `id` (TRANSPORT notation), then strips those exponents and
/// returns the residual polynomial in the result DA.
///
/// Example: DA = 2·x₁ + 3·x₁·x₂ + 4·x₂, id=1, m=1 →
///          result = 2 + 3·x₂  (terms with x₁¹, x₁ factor stripped).
///
/// Arguments:
/// - `da`: DA array — operates on element 0
/// - `id`: TRANSPORT notation id for the first `m` variables
/// - `m`: number of main variables to match
/// - `result`: DA array written with the extracted component (element 0)
pub fn rosy_dapep(
    da: &impl crate::AsDaRef,
    id: impl crate::AsF64,
    m: impl crate::IntoF64,
    result: &mut impl crate::AsDaDst,
) -> Result<()> {
    let da = da.as_da_vec();
    let id = crate::rosy_as_u64(&id);
    let m = crate::rosy_as_usize(&m.into_f64());
    let mut out = result.load_da_vec();
    while out.is_empty() {
        out.push(DA::zero());
    }
    out[0] = DA::zero();

    if da.is_empty() {
        result.store_da_vec(out);
        return Ok(());
    }

    let target = decode_transport_id(id);

    for (monomial, coeff) in da[0].coeffs_iter() {
        // Check whether the first m variables match the target exponents
        let mut matches = true;
        for i in 0..m.min(MAX_VARS) {
            if monomial.exponents[i] != target[i] {
                matches = false;
                break;
            }
        }

        if matches {
            // Strip the matched exponents from the first m variables
            let mut new_exps = monomial.exponents;
            for i in 0..m.min(MAX_VARS) {
                new_exps[i] = 0;
            }
            let new_monomial = Monomial::new(new_exps);
            let existing = out[0].get_coeff(&new_monomial);
            out[0].set_coeff(new_monomial, existing + coeff);
        }
    }
    result.store_da_vec(out);

    Ok(())
}

// ============================================================================
// DAEST
// ============================================================================

/// DAEST A I J R: estimate the size of the J-th order terms of A, COSY's
/// way (COSY 10.2, mpi_dafox.f SUBROUTINE DAEST). The summation norms
/// Y(k) of the terms of order k = 1, 2, ... (with I = 0, the total order;
/// with I > 0, the power of x_I) are fitted by a least-squares line
/// through (k, log Y(k)) over the orders with Y(k) > 0, and R = exp(a J +
/// b). Under DANOTW a power is divided by the variable's weight (and the
/// total order is the sum of those powers). Special cases, as in COSY:
/// R = 0 when A has no term of order 1 or more (or after DANOT 0);
/// R = Y(1) after DANOT 1, whatever J is; with a
/// single nonzero order k, R = Y(k) when J rounds to k, else COSY's
/// warning and 0. I outside 0..number of variables stops the program.
///
/// (Rosy used to return the exact norm Y(J), so 0 for an order A lacks:
/// rosy-team/rosy#123 finding 37.)
pub fn rosy_daest(
    da: &impl crate::AsDaRef,
    i: impl crate::IntoF64,
    j: impl crate::IntoF64,
    result: &mut impl crate::SetF64,
) -> Result<()> {
    let r = daest_vec(&da.as_da_vec(), i.into_f64(), j.into_f64())?;
    result.set_f64(r);
    Ok(())
}

/// Fortran list-directed output of a positive REAL*8 by Intel Fortran, as
/// COSY's PRINT* shows it (from Intel COSY 10.2's DAEST warning): F form
/// with 15 significant digits right-justified in 19 columns and 6 blanks
/// for 0.1 <= x < 1e15, else 1PE22.15E3 right-justified in 24 and a blank.
fn ifort_list_real(x: f64) -> String {
    if (0.1..1e15).contains(&x) {
        let int_digits = if x < 1.0 {
            0
        } else {
            x.log10().floor() as i32 + 1
        };
        let decimals = (15 - int_digits).max(0) as usize;
        let mut f = format!("{x:.decimals$}");
        if decimals == 0 {
            f.push('.');
        }
        format!("{f:>19}      ")
    } else {
        let m = format!("{x:.15E}");
        let (mant, exp) = m.split_once('E').unwrap_or((&m, "0"));
        let exp: i32 = exp.parse().unwrap_or(0);
        let sign = if exp < 0 { '-' } else { '+' };
        format!("{:>24} ", format!("{mant}E{sign}{:03}", exp.abs()))
    }
}

fn daest_vec(da: &[DA], i: f64, j: f64) -> Result<f64> {
    let rt = get_runtime().context("DAEST requires DA to be initialized (call DAINI first)")?;
    let num_vars = rt.config.num_vars;
    let nocut = rt.config.max_order as i64;
    let iv = i.round() as i64;
    if iv < 0 || iv > num_vars as i64 {
        bail!(
            "$$$ ERROR IN DAEST, VARIABLE IS OUT OF RANGE\n    VARIABLE INDEX, BOUND = {iv}, {num_vars}"
        );
    }
    // Summation norms by order (DANORS): norms[k] for k = 0..=nm. Under
    // DANOTW a power is the stored exponent divided by the weight ("FOR
    // WEIGHTED DA COMPUTATION, THE POWER IS DIVIDED BY THE WEIGHT"), and
    // with I = 0 the order is the sum of those powers.
    let n = rt.num_monomials;
    let power_of = |k: usize| -> usize {
        if iv == 0 {
            (0..num_vars)
                .map(|v| rt.deriv_exponent[v * n + k] as usize)
                .sum()
        } else {
            rt.deriv_exponent[(iv as usize - 1) * n + k] as usize
        }
    };
    let mut norms = vec![0.0_f64; 1];
    if let Some(a) = da.first() {
        for &i in &a.nonzero {
            let k = power_of(i as usize);
            if k >= norms.len() {
                norms.resize(k + 1, 0.0);
            }
            norms[k] += a.coeffs[i as usize].abs();
        }
    }
    let nm = norms.len() as i64 - 1;
    if nocut.min(nm) <= 0 {
        return Ok(0.0);
    }
    if nocut == 1 {
        return Ok(norms[1]);
    }
    let points: Vec<(f64, f64)> = (1..norms.len())
        .filter(|&k| norms[k] > 0.0)
        .map(|k| (k as f64, norms[k].ln()))
        .collect();
    match points.len() {
        0 => Ok(0.0),
        1 => {
            let k1 = points[0].0 as i64;
            let y1 = norms[k1 as usize];
            if k1 == j.round() as i64 {
                Ok(y1)
            } else {
                crate::output::write_stdout(&format!(
                    " $$$ WARNING IN DAEST, THERE IS ONLY ONE NON-ZERO TERM.\n     NORM {} AT ORDER{k1:>12}\n     TOO INACCURATE TO MAKE AN ESTIMATE, THUS RETURNING 0.D0.\n",
                    ifort_list_real(y1)
                ));
                Ok(0.0)
            }
        }
        n => {
            // LSLINE: least-squares line y = a x + b, in its operation order.
            let (mut sx, mut sx2, mut sy, mut sxy) = (0.0, 0.0, 0.0, 0.0);
            for &(x, y) in &points {
                sx += x;
                sx2 += x * x;
                sy += y;
                sxy += x * y;
            }
            let n = n as f64;
            let den = n * sx2 - sx * sx;
            let a = (n * sxy - sx * sy) / den;
            let b = (sx2 * sy - sx * sxy) / den;
            Ok((a * j + b).exp())
        }
    }
}

#[cfg(test)]
mod daest_tests {
    use super::*;
    use crate::taylor::{cleanup_taylor, init_taylor};
    use serial_test::serial;

    // COSY 10.2 (probe fx_normal_daest2.fox): DAEST G 3 1 R with two
    // variables stops with "$$$ ERROR IN DAEST, VARIABLE IS OUT OF RANGE"
    // and "VARIABLE INDEX, BOUND = 3 , 2". I is rounded (NINT): 2.4 is
    // variable 2, 2.5 is 3; -0.5 rounds to -1. rosy-team/rosy#123
    // finding 37.
    #[test]
    #[serial]
    fn daest_variable_out_of_range_is_an_error() {
        cleanup_taylor();
        init_taylor(3, 2).unwrap();
        let g = vec![(&DA::variable(1).unwrap() + 5.0).unwrap()];
        let r: Vec<_> = [3.0, 2.5, -0.5, 2.4, 0.0, -0.4]
            .iter()
            .map(|&i| daest_vec(&g, i, 1.0).map_err(|e| e.to_string()))
            .collect();
        cleanup_taylor();
        for k in 0..3 {
            let e = r[k].clone().unwrap_err();
            assert!(
                e.starts_with("$$$ ERROR IN DAEST, VARIABLE IS OUT OF RANGE"),
                "{e}"
            );
        }
        assert!(r[0].clone().unwrap_err().contains("BOUND = 3, 2"));
        // x2 has no power in G: 0. I = 0 and -0.4 (rounds to 0): Y(1) = 1.
        assert_eq!(r[3].clone().unwrap(), 0.0);
        assert_eq!(r[4].clone().unwrap(), 1.0);
        assert_eq!(r[5].clone().unwrap(), 1.0);
    }

    // Intel COSY 10.2's list-directed numbers in the DAEST warning (probe
    // fx_normal_daest2.fox), field by field.
    #[test]
    fn ifort_list_real_matches_cosy() {
        assert_eq!(ifort_list_real(3.0), "   3.00000000000000      ");
        assert_eq!(ifort_list_real(0.05), "  5.000000000000000E-002 ");
        assert_eq!(ifort_list_real(12345.678), "   12345.6780000000      ");
        assert_eq!(ifort_list_real(1e20), "  1.000000000000000E+020 ");
        assert_eq!(ifort_list_real(0.75), "  0.750000000000000      ");
        assert_eq!(ifort_list_real(0.1), "  0.100000000000000      ");
        assert_eq!(ifort_list_real(0.09999999), "  9.999999000000000E-002 ");
        assert_eq!(
            ifort_list_real(999999999999999.9),
            "  1000000000000000.      "
        );
        assert_eq!(ifort_list_real(1e15), "  1.000000000000000E+015 ");
    }
}
