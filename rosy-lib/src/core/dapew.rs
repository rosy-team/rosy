//! DAREA, DAPEW, DAPEE, DAPEA, DAPEP, DAEST — DA power expansion and file I/O routines.
//!
//! - **DAREA**: Read a single DA vector from a file unit.
//! - **DAPEW**: Print DA terms filtered by variable index and order.
//! - **DAPEE**: Extract DA coefficient by TRANSPORT notation id.
//! - **DAPEA**: Extract DA coefficient by explicit exponent array.
//! - **DAPEP**: Extract parameter-dependent component of a DA.
//! - **DAEST**: Estimate the size (summation norm) of j-th order terms.

use anyhow::{Context, Result};

use crate::core::display::RosyDisplay;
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
/// the coefficient, the order and one exponent per variable. A block in
/// one-component DAPRV layout (coefficient, then the exponents as one run of
/// digits) is still accepted.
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

    // `None` until the first line tells which layout this is.
    let mut write_layout: Option<bool> = None;
    loop {
        let line = rosy_read_from_unit(unit).context("Failed to read data line in DAREA")?;
        let trimmed = line.trim();

        // Separator line ends the block
        if trimmed.chars().all(|c| c == '-') && !trimmed.is_empty() {
            break;
        }
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.contains("COEFFICIENT") {
            write_layout = Some(true);
            continue;
        }
        if trimmed.starts_with("ALL COMPONENTS ZERO") {
            write_layout = Some(true);
            continue;
        }
        let tokens: Vec<&str> = trimmed.split_whitespace().collect();
        let write = *write_layout.get_or_insert(false);

        let (coeff, exponents) = if write {
            // I, coefficient, order, exponents...
            if tokens.len() < 3 {
                continue;
            }
            let mut exponents = [0u8; MAX_VARS];
            for (i, tok) in tokens[3..].iter().enumerate().take(nv) {
                exponents[i] = parse_exp(tok);
            }
            (parse_coeff(tokens[1]), exponents)
        } else {
            // DAPRV layout: `{coeff:17.12}     {concatenated_exps}`
            if tokens.len() < 2 {
                continue;
            }
            let mut exponents = [0u8; MAX_VARS];
            for (i, ch) in tokens[1].chars().enumerate().take(nv) {
                exponents[i] = ch.to_digit(10).unwrap_or_else(|| {
                    crate::strict::lossy(|| {
                        format!("exponent digit {ch:?} in {:?} read as 0", tokens[1])
                    });
                    0
                }) as u8;
            }
            (parse_coeff(tokens[0]), exponents)
        };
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

/// Print the terms of a DA vector that have exponent `order_n` in variable `var_i`.
///
/// If `var_i == 0` all terms of total order `order_n` are printed.
///
/// Arguments:
/// - `unit`: output unit (6 = stdout)
/// - `da`: DA array — operates on element 0
/// - `var_i`: 1-based variable index (0 = filter by total order)
/// - `order_n`: the target order/exponent value
pub fn rosy_dapew(
    unit: impl crate::AsF64,
    da: &impl crate::AsDaRef,
    var_i: impl crate::IntoF64,
    order_n: impl crate::IntoF64,
) -> Result<()> {
    let unit = crate::rosy_as_u64(&unit);
    let da = da.as_da_vec();
    let var_i = crate::rosy_as_usize(&var_i.into_f64());
    let order_n = crate::rosy_as_u32(&order_n.into_f64());
    use crate::core::file_io::rosy_write_to_unit;

    if da.is_empty() {
        return Ok(());
    }

    let num_vars = get_runtime()
        .context("DAPEW requires DA initialized")?
        .config
        .num_vars;

    let da0 = &da[0];
    let mut output = String::new();

    // COSY DAPEW header format
    output.push_str(&format!(
        "        ORDER{:>4}  IN COLUMN{:>5}\n",
        order_n, var_i
    ));
    output.push_str("     I  COEFFICIENT          ORDER EXPONENTS\n");

    let mut terms: Vec<(Monomial, f64)> = da0
        .coeffs_iter()
        .into_iter()
        .filter(|(monomial, _coeff)| {
            if var_i > 0 && var_i <= MAX_VARS {
                monomial.exponents[var_i - 1] as u32 == order_n
            } else {
                monomial.total_order as u32 == order_n
            }
        })
        .collect();

    // Sort by total order ascending then lexicographic
    terms.sort_by(|(a, _), (b, _)| {
        a.total_order
            .cmp(&b.total_order)
            .then_with(|| a.exponents.cmp(&b.exponents))
    });

    for (idx, (monomial, coeff)) in terms.iter().enumerate() {
        let order = monomial.total_order;
        let exp_parts: Vec<String> = (0..num_vars.min(MAX_VARS))
            .map(|i| format!("{:>2}", monomial.exponents[i]))
            .collect();
        let exp_str = exp_parts.join(" ");
        output.push_str(&format!(
            "  {:>4}  {} {:>5}   {}\n",
            idx + 1,
            coeff.rosy_display(),
            order,
            exp_str
        ));
    }

    // COSY separator: 5 spaces + 35 dashes
    output.push_str("     ");
    output.push_str(&"-".repeat(35));
    output.push('\n');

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

/// Estimate the size of j-th order terms of a DA vector (summation norm).
///
/// - If `i > 0`: sums |coeff| for all terms where the exponent of variable i equals j.
/// - If `i == 0`: sums |coeff| for all terms of total order j.
///
/// Arguments:
/// - `da`: DA array — operates on element 0
/// - `i`: variable index (1-based; 0 = aggregate over all variables at order j)
/// - `j`: target order
/// - `result`: written with the summation norm estimate
/// DAEST with the DA and the result typed or untyped.
pub fn rosy_daest(
    da: &impl crate::AsDaRef,
    i: usize,
    j: u32,
    result: &mut impl crate::SetF64,
) -> Result<()> {
    let mut r = 0.0;
    daest_vec(&da.as_da_vec(), i, j, &mut r)?;
    result.set_f64(r);
    Ok(())
}

fn daest_vec(da: &Vec<DA>, i: usize, j: u32, result: &mut f64) -> Result<()> {
    *result = 0.0;
    if da.is_empty() {
        return Ok(());
    }

    for (monomial, coeff) in da[0].coeffs_iter() {
        let matches = if i > 0 && i <= MAX_VARS {
            monomial.exponents[i - 1] as u32 == j
        } else {
            monomial.total_order as u32 == j
        };

        if matches {
            *result += coeff.abs();
        }
    }

    Ok(())
}
