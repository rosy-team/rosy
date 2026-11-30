//! DA coefficient-level operations: DASCL, DASGN, DADER, DAINT, DANORO, DANORS,
//! DAFSET, DAFILT, DARAN, DAGMD, DACODE, DAFLO, CDFLO, DANOW, CDF2, CDNF, CDNFDA, CDNFDS.

use anyhow::{Context, Result, bail, ensure};
use num_complex::Complex64;

use crate::taylor::config::DERIV_INVALID;
use crate::taylor::da::{DA as GenericDA, DACoefficient};
use crate::taylor::{CD, DA, get_runtime, set_filter_da};

/// DASCL: Scale all coefficients of every DA element in the array by `scalar`.
///
/// Equivalent to `da[i] *= scalar` for all terms i.
/// DASCL (Rosy form): multiply every DA of the argument by `scalar`. The
/// argument may be a DA, a DA array or an untyped cell.
pub fn rosy_dascl(da: &mut impl crate::AsDaDst, scalar: f64) -> Result<()> {
    let mut v = da.load_da_vec();
    dascl_vec(&mut v, scalar)?;
    da.store_da_vec(v);
    Ok(())
}

fn dascl_vec(da: &mut Vec<DA>, scalar: f64) -> Result<()> {
    for da_el in da.iter_mut() {
        *da_el = (&*da_el * scalar).context("DASCL: failed to scale DA element")?;
    }
    Ok(())
}

/// DASGN: Negate all coefficients of every DA element in the array (sign flip).
///
/// Equivalent to `da[i] *= -1` for all terms i.
/// DASGN (Rosy form): negate every DA of the argument (DA, DA array or
/// untyped cell).
pub fn rosy_dasgn(da: &mut impl crate::AsDaDst) -> Result<()> {
    let mut v = da.load_da_vec();
    dasgn_vec(&mut v)?;
    da.store_da_vec(v);
    Ok(())
}

fn dasgn_vec(da: &mut Vec<DA>) -> Result<()> {
    for da_el in da.iter_mut() {
        *da_el = -(&*da_el);
    }
    Ok(())
}

/// DADER: Differentiate every DA element in the array w.r.t. variable `var_index` (1-based).
///
/// For each monomial m_k with exponent e_v > 0 in variable v, the derivative contributes
/// `coeff_k * e_v` to the monomial with exponent v decremented by 1.
/// DADER (Rosy form, in place) on a DA, a DA array or an untyped cell.
pub fn rosy_dader(da: &mut impl crate::AsDaDst, var_index: usize) -> Result<()> {
    let mut v = da.load_da_vec();
    dader_vec(&mut v, var_index)?;
    da.store_da_vec(v);
    Ok(())
}

fn dader_vec(da: &mut Vec<DA>, var_index: usize) -> Result<()> {
    // Acquire tables and release lock before building new DAs
    let (epsilon, _num_vars, deriv_target_v, deriv_exp_v) = {
        let rt = get_runtime().context("DADER requires DA to be initialized (call DAINI first)")?;
        let num_vars = rt.config.num_vars;
        if var_index == 0 || var_index > num_vars {
            bail!(
                "DADER: variable index {} out of range [1, {}]",
                var_index,
                num_vars
            );
        }
        let v = var_index - 1;
        let n = rt.num_monomials;
        let base = v * n;
        let deriv_target_v = rt.deriv_target[base..base + n].to_vec();
        let deriv_exp_v = rt.deriv_exponent[base..base + n].to_vec();
        (rt.config.epsilon, num_vars, deriv_target_v, deriv_exp_v)
    };

    for da_el in da.iter_mut() {
        // Snapshot: (flat_index, coefficient)
        let source: Vec<(usize, f64)> = da_el
            .nonzero
            .iter()
            .map(|&k| (k as usize, da_el.coeffs[k as usize]))
            .collect();

        let mut new_da = DA::zero();

        for (k, coeff_k) in source {
            let target = deriv_target_v[k];
            if target == DERIV_INVALID {
                continue; // exponent of v in monomial k is 0 → derivative is 0
            }
            let exp = deriv_exp_v[k] as f64;
            let new_coeff = coeff_k * exp;
            if new_coeff.abs() > epsilon {
                // Mapping is injective, so each target gets at most one contribution
                new_da.coeffs[target as usize] = new_coeff;
                new_da.nonzero.push(target);
            }
        }

        *da_el = new_da;
    }
    Ok(())
}

/// DAINT: Integrate every DA element in the array w.r.t. variable `var_index` (1-based).
///
/// For each monomial m_k with coefficient c_k, the integral contributes
/// `c_k / (e_v + 1)` to the monomial with exponent v incremented by 1.
/// Terms that would exceed the truncation order are dropped.
pub fn rosy_daint(da: &mut impl crate::AsDaDst, var_index: impl crate::IntoF64) -> Result<()> {
    let var_index = crate::rosy_as_usize(&var_index.into_f64());
    let mut da_vec = da.load_da_vec();
    rosy_daint_inner(&mut da_vec, var_index)?;
    da.store_da_vec(da_vec);
    Ok(())
}

fn rosy_daint_inner(da: &mut Vec<DA>, var_index: usize) -> Result<()> {
    let num_vars = get_runtime()
        .context("DAINT requires DA to be initialized (call DAINI first)")?
        .config
        .num_vars;
    if var_index == 0 || var_index > num_vars {
        bail!(
            "DAINT: variable index {} out of range [1, {}]",
            var_index,
            num_vars
        );
    }
    // The same integral as `F%-i`: it truncates at the momentary DANOT
    // order, not the DAINI order, and steps by the DANOTW weight.
    for da_el in da.iter_mut() {
        *da_el = crate::intrinsics::derive::da_antiderivative(da_el, var_index - 1)?;
    }
    Ok(())
}

/// DANORO: Remove all odd-order terms from every DA element in the array.
///
/// Keeps only terms whose total monomial order is even (0, 2, 4, …).
/// DANORO (Rosy form) on a DA, a DA array or an untyped cell.
pub fn rosy_danoro(da: &mut impl crate::AsDaDst) -> Result<()> {
    let mut v = da.load_da_vec();
    danoro_vec(&mut v)?;
    da.store_da_vec(v);
    Ok(())
}

fn danoro_vec(da: &mut Vec<DA>) -> Result<()> {
    let monomial_orders = {
        let rt =
            get_runtime().context("DANORO requires DA to be initialized (call DAINI first)")?;
        rt.monomial_orders.clone()
    };

    for da_el in da.iter_mut() {
        let mut i = 0;
        while i < da_el.nonzero.len() {
            let flat = da_el.nonzero[i] as usize;
            if monomial_orders[flat] % 2 == 1 {
                da_el.nonzero.swap_remove(i);
                da_el.coeffs[flat] = 0.0;
                // don't advance i — the swapped-in element needs to be checked
            } else {
                i += 1;
            }
        }
    }
    Ok(())
}

/// DANORS: Remove all coefficients whose absolute value is below `threshold`.
///
/// Keeps only terms with |c| >= threshold.
/// DANORS (Rosy form) on a DA, a DA array or an untyped cell.
pub fn rosy_danors(da: &mut impl crate::AsDaDst, threshold: f64) -> Result<()> {
    let mut v = da.load_da_vec();
    danors_vec(&mut v, threshold)?;
    da.store_da_vec(v);
    Ok(())
}

fn danors_vec(da: &mut Vec<DA>, threshold: f64) -> Result<()> {
    for da_el in da.iter_mut() {
        let mut i = 0;
        while i < da_el.nonzero.len() {
            let flat = da_el.nonzero[i] as usize;
            if da_el.coeffs[flat].abs() < threshold {
                da_el.nonzero.swap_remove(i);
                da_el.coeffs[flat] = 0.0;
            } else {
                i += 1;
            }
        }
    }
    Ok(())
}

// ── COSY's argument forms (`.fox` programs) ─────────────────────────────────
//
// In COSY syntax DADER, DASCL, DASGN, DANORO and DANORS take COSY's
// arguments and compute what COSY's Fortran does (mpi_dafox.f of COSY
// 10.2, checked against Intel COSY 10.2; rosy-team/rosy#123 finding 36).
// The `.rosy` forms above keep Rosy's own meanings.

/// COSY's `NINT`: the nearest whole number, halves away from zero.
fn cosy_nint(x: f64) -> i64 {
    x.round() as i64
}

/// The DA argument of a procedure that COSY only runs on a DA (it stops
/// with `$$$ ERROR, VARIABLE <n> HAS WRONG TYPE: CD` otherwise).
fn cosy_da_only(v: crate::RosyValue, proc_name: &str) -> Result<DA> {
    match v {
        crate::RosyValue::DA(d) => Ok(d),
        other => bail!(
            "$$$ ERROR, VARIABLE HAS WRONG TYPE: {} (1ST ARGUMENT OF {proc_name}, which takes a DA)",
            other.kind_name()
        ),
    }
}

/// The derivative in variable `v` (0-based) with no truncation: COSY's
/// DADER keeps a term above the momentary DANOT order (x1^4 stored before
/// DANOT 2 gives 4x1^3).
fn der_untruncated<T: DACoefficient>(da: &GenericDA<T>, v: usize) -> Result<GenericDA<T>> {
    let rt = get_runtime().context("DADER requires DA to be initialized (call DAINI first)")?;
    let n = rt.num_monomials;
    let base = v * n;
    let mut coeffs = T::pool_alloc(n);
    let mut nonzero = Vec::new();
    for &k in &da.nonzero {
        let k = k as usize;
        let power = rt.deriv_exponent[base + k];
        let target = rt.deriv_target[base + k];
        if power == 0 || target == DERIV_INVALID {
            continue;
        }
        coeffs[target as usize] = da.coeffs[k] * T::from_usize(power as usize);
        nonzero.push(target);
    }
    nonzero.sort_unstable();
    Ok(GenericDA { coeffs, nonzero })
}

/// COSY `DADER i F G`: G is the derivative of F with respect to x_i.
/// `i` is rounded and its sign ignored; 0 stops (`$$$ ERROR IN DADER,
/// VARIABLE NUMBER IS 0`). F may be a DA or CD (G has F's type); a real
/// or complex F, or `i` above the number of variables, gives a zero DA
/// (CD for a CD or complex F). Nothing is truncated.
pub fn rosy_dader_cosy(
    index: f64,
    input: &impl crate::DaCdSrc,
    result: &mut impl crate::DaCdDst,
) -> Result<()> {
    use crate::RosyValue;
    let iv = cosy_nint(index).unsigned_abs() as usize;
    if iv == 0 {
        bail!("$$$ ERROR IN DADER, VARIABLE NUMBER IS 0");
    }
    let num_vars = get_runtime()
        .context("DADER requires DA to be initialized (call DAINI first)")?
        .config
        .num_vars;
    let out = match input.da_cd_value() {
        RosyValue::RE(_) => RosyValue::DA(DA::zero()),
        RosyValue::CM(_) => RosyValue::CD(CD::zero()),
        RosyValue::DA(_) if iv > num_vars => RosyValue::DA(DA::zero()),
        RosyValue::CD(_) if iv > num_vars => RosyValue::CD(CD::zero()),
        RosyValue::DA(d) => RosyValue::DA(der_untruncated(&d, iv - 1)?),
        RosyValue::CD(c) => RosyValue::CD(der_untruncated(&c, iv - 1)?),
        other => bail!(
            "$$$ ERROR, VARIABLE HAS WRONG TYPE: {} (2ND ARGUMENT OF DADER)",
            other.kind_name()
        ),
    };
    result.store_da_cd(out)
}

/// COSY `DAINT i F G`: G is the integral of F with respect to x_i (COSY
/// 10.2, mpi_dafox.f SUBROUTINE DAINT). `i` is rounded and its sign
/// ignored; 0 stops (`$$$ ERROR IN DAINT, VARIABLE NUMBER IS 0`), and so
/// does `i` above the number of variables (COSY crashes there with an
/// integer division by zero). A real F = c gives the DA c x_i, a complex
/// one the CD c x_i; a DA or CD F gives G of its type, integrated by
/// `da_integral_cosy` (terms at or above the DANOT order dropped, nothing
/// else truncated or filtered).
pub fn rosy_daint_cosy(
    index: f64,
    input: &impl crate::DaCdSrc,
    result: &mut impl crate::DaCdDst,
) -> Result<()> {
    use crate::RosyValue;
    let iv = cosy_nint(index).unsigned_abs() as usize;
    if iv == 0 {
        bail!("$$$ ERROR IN DAINT, VARIABLE NUMBER IS 0");
    }
    let num_vars = get_runtime()
        .context("DAINT requires DA to be initialized (call DAINI first)")?
        .config
        .num_vars;
    if iv > num_vars {
        bail!(
            "$$$ ERROR IN DAINT, VARIABLE NUMBER {iv} IS ABOVE THE NUMBER OF VARIABLES {num_vars}"
        );
    }
    let out = match input.da_cd_value() {
        RosyValue::RE(c) => RosyValue::DA(DA::from_cells([(variable_index(iv)?, c)])),
        RosyValue::CM(c) => RosyValue::CD(CD::from_cells([(variable_index(iv)?, c)])),
        RosyValue::DA(d) => RosyValue::DA(crate::intrinsics::derive::da_integral_cosy(&d, iv - 1)?),
        RosyValue::CD(c) => RosyValue::CD(crate::intrinsics::derive::da_integral_cosy(&c, iv - 1)?),
        other => bail!(
            "$$$ ERROR, VARIABLE HAS WRONG TYPE: {} (2ND ARGUMENT OF DAINT)",
            other.kind_name()
        ),
    };
    result.store_da_cd(out)
}

/// Rosy's monomial index of the variable x_iv (1-based).
fn variable_index(iv: usize) -> Result<u32> {
    Ok(get_runtime()?.variable_indices[iv - 1])
}

/// The 1-based variable number of DASCL/DANORO/DANORS, checked like COSY
/// (`$$$ ERROR IN DASCL, VARIABLE IS OUT OF RANGE / VARIABLE INDEX, BOUND
/// = 4, 3`). `lowest` is 1 for DASCL and 0 for DANORO/DANORS.
fn cosy_variable_in_range(
    index: f64,
    lowest: i64,
    num_vars: usize,
    proc_name: &str,
) -> Result<usize> {
    let iv = cosy_nint(index);
    if iv < lowest || iv > num_vars as i64 {
        bail!(
            "$$$ ERROR IN {proc_name}, VARIABLE IS OUT OF RANGE\n    VARIABLE INDEX, BOUND = {iv}, {num_vars}"
        );
    }
    Ok(iv as usize)
}

/// COSY `DASCL F i a G`: G is F with x_i replaced by a*x_i, so each term
/// is multiplied by a^(power of x_i). F must be a DA; `i` (rounded) must
/// be 1..=nv. Terms whose new coefficient is below DAEPS in size are
/// dropped; nothing is truncated at the DANOT order.
pub fn rosy_dascl_cosy(
    input: &impl crate::DaCdSrc,
    index: f64,
    factor: f64,
    result: &mut impl crate::DaCdDst,
) -> Result<()> {
    let f = cosy_da_only(input.da_cd_value(), "DASCL")?;
    let rt = get_runtime().context("DASCL requires DA to be initialized (call DAINI first)")?;
    let iv = cosy_variable_in_range(index, 1, rt.config.num_vars, "DASCL")?;
    let n = rt.num_monomials;
    let base = (iv - 1) * n;
    let epsilon = rt.config.epsilon;
    // COSY's table BR(k) = BR(k-1)*a, so a^k rounds as in COSY.
    let mut powers = vec![1.0f64];
    let mut coeffs = <f64 as DACoefficient>::pool_alloc(n);
    let mut nonzero = Vec::new();
    for &k in &f.nonzero {
        let k = k as usize;
        let p = rt.deriv_exponent[base + k] as usize;
        while powers.len() <= p {
            let last = *powers.last().unwrap();
            powers.push(last * factor);
        }
        let c = f.coeffs[k] * powers[p];
        if c.abs() < epsilon {
            continue;
        }
        coeffs[k] = c;
        nonzero.push(k as u32);
    }
    drop(rt);
    result.store_da_cd(crate::RosyValue::DA(GenericDA { coeffs, nonzero }))
}

/// COSY `DASGN F n S G`: makes the first n linear coefficients of F
/// positive by flipping the signs of variables. S(1..n) gets the sign of
/// each linear coefficient (-1 for a negative one, 1 for zero or
/// positive), and G = F(S(1)x1, ..., S(n)xn, x_n+1, ...). If no sign
/// flips, G is a copy of F, which (COSY's DACOP) drops terms above the
/// momentary DANOT order; a flipped G keeps them. n above the number of
/// variables stops (`$$$ ERROR IN DASGN, 2ND ARGUMENT > DA DIMENSION
/// NVMAX 3`); n <= 0 copies F and leaves S alone.
pub fn rosy_dasgn_cosy(
    input: &impl crate::DaCdSrc,
    count: f64,
    signs: &mut impl crate::ReCellsDst,
    result: &mut impl crate::DaCdDst,
) -> Result<()> {
    let f = cosy_da_only(input.da_cd_value(), "DASGN")?;
    let rt = get_runtime().context("DASGN requires DA to be initialized (call DAINI first)")?;
    let num_vars = rt.config.num_vars;
    let nsn = cosy_nint(count);
    if nsn > num_vars as i64 {
        bail!("$$$ ERROR IN DASGN, 2ND ARGUMENT > DA DIMENSION NVMAX {num_vars}");
    }
    let nsn = nsn.max(0) as usize;
    let epsilon = rt.config.epsilon;
    let max_order = rt.config.max_order;

    // COSY's DACLIN: the coefficient of the order-1 term with exponent 1
    // in x_i (a variable with a DANOTW weight above 1 has none).
    let mut linear = vec![0.0f64; num_vars];
    for &k in &f.nonzero {
        let k = k as usize;
        if rt.monomial_orders[k] != 1 || f.coeffs[k].abs() < epsilon {
            continue;
        }
        let exps = &rt.monomial_list[k].exponents;
        if let Some(i) = (0..num_vars).find(|&i| exps[i] == 1) {
            linear[i] = f.coeffs[k];
        }
    }
    let flip: Vec<bool> = linear[..nsn].iter().map(|&c| c < 0.0).collect();
    let sign_values: Vec<f64> = flip.iter().map(|&b| if b { -1.0 } else { 1.0 }).collect();
    if nsn > 0 {
        signs.set_re_cells(&sign_values).map_err(|e| {
            anyhow::anyhow!(
                "$$$ ERROR IN DASGN, 3RD ARGUMENT IS NOT AN ARRAY OF {nsn} ELEMENTS ({e}; \
                 COSY writes the signs into the variables declared after it)"
            )
        })?;
    }

    let n = rt.num_monomials;
    let mut coeffs = <f64 as DACoefficient>::pool_alloc(n);
    let mut nonzero = Vec::new();
    if flip.iter().any(|&b| b) {
        for &k in &f.nonzero {
            let k = k as usize;
            let exps = &rt.monomial_list[k].exponents;
            // The stored exponent's parity, as COSY's DAENC gives it.
            let odd_flips = (0..nsn).filter(|&i| flip[i] && exps[i] % 2 == 1).count();
            coeffs[k] = if odd_flips % 2 == 1 {
                -f.coeffs[k]
            } else {
                f.coeffs[k]
            };
            nonzero.push(k as u32);
        }
    } else {
        for &k in &f.nonzero {
            let k = k as usize;
            if rt.monomial_orders[k] as u32 > max_order || f.coeffs[k].abs() < epsilon {
                continue;
            }
            coeffs[k] = f.coeffs[k];
            nonzero.push(k as u32);
        }
    }
    drop(rt);
    result.store_da_cd(crate::RosyValue::DA(GenericDA { coeffs, nonzero }))
}

/// COSY `DANORO F i m C N` (maximum norms) and `DANORS F i m C N` (sums):
/// sort the terms of F by their power of x_i (by their order when i = 0;
/// under DANOTW, powers are divided by the weight and i = 0 sums them),
/// put the norm of the power-k part in C(k+1) and the highest power in
/// N. Only C(1..N+1) is written. F must be a DA, C an array, i (rounded)
/// in 0..=nv, and the size m (rounded) at least N+1; COSY stops
/// otherwise, with the messages below.
fn danorm_cosy(
    input: &impl crate::DaCdSrc,
    index: f64,
    size: f64,
    norms: &mut impl crate::ReCellsDst,
    highest: &mut impl crate::SetF64,
    sum: bool,
) -> Result<()> {
    let proc_name = if sum { "DANORS" } else { "DANORO" };
    let f = cosy_da_only(input.da_cd_value(), proc_name)?;
    let rt = get_runtime()
        .with_context(|| format!("{proc_name} requires DA to be initialized (call DAINI first)"))?;
    if !norms.is_re_array() {
        bail!("$$$ ERROR IN {proc_name}, 4TH ARGUMENT IS NOT ARRAY.");
    }
    let num_vars = rt.config.num_vars;
    let iv = cosy_variable_in_range(index, 0, num_vars, proc_name)?;
    let n = rt.num_monomials;
    let power_of = |k: usize| -> usize {
        if iv == 0 {
            (0..num_vars)
                .map(|v| rt.deriv_exponent[v * n + k] as usize)
                .sum()
        } else {
            rt.deriv_exponent[(iv - 1) * n + k] as usize
        }
    };
    let mut parts: Vec<f64> = vec![0.0];
    let mut nn = 0usize;
    for &k in &f.nonzero {
        let k = k as usize;
        let p = power_of(k);
        if parts.len() <= p {
            parts.resize(p + 1, 0.0);
        }
        nn = nn.max(p);
        let a = f.coeffs[k].abs();
        parts[p] = if sum { parts[p] + a } else { parts[p].max(a) };
    }
    drop(rt);
    if cosy_nint(size) < nn as i64 + 1 {
        bail!(
            "$$$ ERROR IN {proc_name}, 3RD ARGUMENT < (HIGHEST POWER)+1 = {}",
            nn + 1
        );
    }
    highest.set_f64(nn as f64);
    norms.set_re_cells(&parts[..=nn])
}

/// COSY `DANORO F i m C N`: maximum norms of the power-sorted parts.
pub fn rosy_danoro_cosy(
    input: &impl crate::DaCdSrc,
    index: f64,
    size: f64,
    norms: &mut impl crate::ReCellsDst,
    highest: &mut impl crate::SetF64,
) -> Result<()> {
    danorm_cosy(input, index, size, norms, highest, false)
}

/// COSY `DANORS F i m C N`: summation norms of the power-sorted parts.
pub fn rosy_danors_cosy(
    input: &impl crate::DaCdSrc,
    index: f64,
    size: f64,
    norms: &mut impl crate::ReCellsDst,
    highest: &mut impl crate::SetF64,
) -> Result<()> {
    danorm_cosy(input, index, size, norms, highest, true)
}

/// DAFSET: Set the DA filtering template, or turn filtering off with 0.
///
/// A monomial survives DAFILT and every DA/CD multiplication only if it has
/// a nonzero coefficient in the first component of the template.
pub fn rosy_dafset(template: &impl crate::AsDaRef) -> Result<()> {
    let template_da = template.as_da_vec();
    if template_da.is_empty() || (template_da.len() == 1 && template_da[0].is_zero()) {
        set_filter_da(None)
    } else {
        set_filter_da(Some(template_da))
    }
}

/// DAFILT: Filter `input` through the template set by DAFSET, writing to `result`.
pub fn rosy_dafilt(input: &impl crate::AsDaRef, result: &mut impl crate::AsDaDst) -> Result<()> {
    let input = input.as_da_vec();
    let mask = get_runtime()
        .context("DAFILT requires DA initialized")?
        .filter_mask
        .clone();
    let out = match mask {
        None => input,
        Some(mask) => input
            .iter()
            .map(|src| {
                let mut new_da = DA::zero();
                for &k in &src.nonzero {
                    if mask[k as usize] {
                        new_da.coeffs[k as usize] = src.coeffs[k as usize];
                        new_da.nonzero.push(k);
                    }
                }
                new_da
            })
            .collect(),
    };
    result.store_da_vec(out);
    Ok(())
}

/// DARAN: Fill every DA element in `da` with random coefficients in [-1, 1].
///
/// `sparsity` is the fraction of monomials that will be set nonzero
/// (0.0 = all zero, 1.0 = all filled). Uses the global Rosy RNG.
/// DARAN on a DA, a DA array or an untyped cell.
pub fn rosy_daran(da: &mut impl crate::AsDaDst, sparsity: f64) -> Result<()> {
    let mut v = da.load_da_vec();
    if v.is_empty() {
        v.push(DA::zero());
    }
    daran_vec(&mut v, sparsity)?;
    da.store_da_vec(v);
    Ok(())
}

fn daran_vec(da: &mut Vec<DA>, sparsity: f64) -> Result<()> {
    let (num_monomials, epsilon) = {
        let rt = get_runtime().context("DARAN requires DA to be initialized (call DAINI first)")?;
        (rt.num_monomials, rt.config.epsilon)
    };

    let sparsity = sparsity.clamp(0.0, 1.0);

    for da_el in da.iter_mut() {
        *da_el = DA::zero();
        for k in 0..num_monomials {
            if crate::core::rng::rng_f64() < sparsity {
                let val = crate::core::rng::rng_f64_symmetric();
                if val.abs() > epsilon {
                    da_el.coeffs[k] = val;
                    da_el.nonzero.push(k as u32);
                }
            }
        }
    }
    Ok(())
}

/// DAGMD: Compute the Lie derivative ∇g · f (gradient of g dotted with vector field f).
///
/// `result = Σᵢ (∂g/∂xᵢ) * f[i]`
///
/// Arguments:
/// - `g`: single-component DA (scalar field)
/// - `f`: array of DAs (vector field, `dim` components)
/// - `result`: single-component DA output
/// - `dim`: number of components of f
/// DAGMD with each argument a DA, a DA array or an untyped cell.
pub fn rosy_dagmd(
    g: &impl crate::AsDaRef,
    f: &impl crate::AsDaRef,
    result: &mut impl crate::AsDaDst,
    dim: usize,
) -> Result<()> {
    let mut out = result.load_da_vec();
    dagmd_vec(&g.as_da_vec(), &f.as_da_vec(), &mut out, dim)?;
    result.store_da_vec(out);
    Ok(())
}

fn dagmd_vec(g: &Vec<DA>, f: &Vec<DA>, result: &mut Vec<DA>, dim: usize) -> Result<()> {
    let (epsilon, num_vars, deriv_targets, deriv_exponents, n) = {
        let rt = get_runtime().context("DAGMD requires DA to be initialized (call DAINI first)")?;
        let num_vars = rt.config.num_vars;
        (
            rt.config.epsilon,
            num_vars,
            rt.deriv_target.clone(),
            rt.deriv_exponent.clone(),
            rt.num_monomials,
        )
    };

    if dim > num_vars {
        bail!(
            "DAGMD: dim ({}) exceeds number of DA variables ({})",
            dim,
            num_vars
        );
    }
    if f.len() < dim {
        bail!("DAGMD: f array has {} elements but dim={}", f.len(), dim);
    }

    // g is a single-component DA; we compute ∂g/∂xᵢ for each i, multiply by f[i], accumulate
    let g0 = g
        .get(0)
        .ok_or_else(|| anyhow::anyhow!("DAGMD: g is empty"))?;

    let mut acc = DA::zero();

    for i in 0..dim {
        // Compute ∂g/∂xᵢ (derivative w.r.t. variable i+1, 0-based: i)
        let v = i;
        let base = v * n;
        let deriv_target_v = &deriv_targets[base..base + n];
        let deriv_exp_v = &deriv_exponents[base..base + n];

        let mut dg_dxi = DA::zero();
        for &k in &g0.nonzero {
            let target = deriv_target_v[k as usize];
            if target == DERIV_INVALID {
                continue;
            }
            let exp = deriv_exp_v[k as usize] as f64;
            let new_coeff = g0.coeffs[k as usize] * exp;
            if new_coeff.abs() > epsilon {
                dg_dxi.coeffs[target as usize] = new_coeff;
                dg_dxi.nonzero.push(target);
            }
        }

        // Multiply dg_dxi by f[i] and add to accumulator
        let fi = &f[i];
        let product = (&dg_dxi * fi).context("DAGMD: multiplication failed")?;
        acc = (&acc + &product).context("DAGMD: addition failed")?;
    }

    if let Some(r) = result.get_mut(0) {
        *r = acc;
    } else {
        result.push(acc);
    }

    Ok(())
}

/// DACODE: the exponents of every monomial, in COSY's numbering.
///
/// `params` is a DA setup (order, number of variables, optionally the
/// weights, as WRITEM stores it), checked against the current DAINI setup
/// as COSY's DACHK does. `size` must be at least the number of monomials.
/// Element k of `result` receives the exponents of COSY's monomial number
/// k (rosy-team/rosy#123 finding 37): a VE of one exponent per variable, a
/// RE with one variable. COSY's numbering, not Rosy's storage order: see
/// `taylor::cosy_numbering`.
pub fn rosy_dacode(
    params: &impl crate::PolvalReSrc,
    size: usize,
    result: &mut impl crate::DacodeDst,
) -> Result<()> {
    let rows = dacode_rows(&params.to_re_vec(), size)?;
    result.store_exponents(rows)
}

fn dacode_rows(params: &[f64], size: usize) -> Result<Vec<Vec<f64>>> {
    let rt = get_runtime().context("DACODE requires DA to be initialized (call DAINI first)")?;
    crate::taylor::cosy_numbering::check_da_setup(&rt, params, "DACODE")?;
    if size < rt.num_monomials {
        bail!(
            "DACODE: array length (2nd argument) {size} not enough, need {}",
            rt.num_monomials
        );
    }
    let nv = rt.config.num_vars;
    let numbering = crate::taylor::cosy_numbering::cosy_numbering(&rt)?;
    Ok(numbering
        .rosy_index
        .iter()
        .map(|&i| {
            rt.monomial_list[i as usize].exponents[..nv]
                .iter()
                .map(|&e| e as f64)
                .collect()
        })
        .collect())
}

// ============================================================================
// Generic Lie series flow (shared by DAFLO and CDFLO)
// ============================================================================

/// Compute the Lie derivative L_f(g) = ∇g · f = Σᵢ (∂g/∂xᵢ) · fᵢ
/// for a single scalar DA `g` and vector field `f`.
///
/// Generic over coefficient type T (f64 or Complex64).
fn lie_derivative_scalar<T: DACoefficient>(
    g: &GenericDA<T>,
    f: &[GenericDA<T>],
    dim: usize,
    epsilon: f64,
    deriv_targets: &[u32],
    deriv_exponents: &[u8],
    n: usize,
) -> Result<GenericDA<T>> {
    let mut acc = GenericDA::<T>::zero();

    for i in 0..dim {
        let base = i * n;
        let deriv_target_v = &deriv_targets[base..base + n];
        let deriv_exp_v = &deriv_exponents[base..base + n];

        // Compute ∂g/∂xᵢ
        let mut dg_dxi = GenericDA::<T>::zero();
        for &k in &g.nonzero {
            let target = deriv_target_v[k as usize];
            if target == DERIV_INVALID {
                continue;
            }
            let exp = T::from_usize(deriv_exp_v[k as usize] as usize);
            let new_coeff = g.coeffs[k as usize] * exp;
            if new_coeff.abs() > epsilon {
                dg_dxi.coeffs[target as usize] = new_coeff;
                dg_dxi.nonzero.push(target);
            }
        }

        // Multiply ∂g/∂xᵢ by f[i] and accumulate
        let product = (&dg_dxi * &f[i]).context("Lie derivative: multiplication failed")?;
        acc = (&acc + &product).context("Lie derivative: addition failed")?;
    }

    Ok(acc)
}

/// Generic Lie series flow: computes exp(L_f)(ic) for time step 1.
///
/// For each component i of the initial condition, iterates:
///   term_0 = ic\[i\]
///   term_k = (1/k) · L_f(term_{k-1})
///   result\[i\] = Σ term_k
///
/// Converges to machine accuracy for polynomial vector fields;
/// DA truncation guarantees termination for any smooth f.
fn flow_impl<T: DACoefficient>(
    name: &str,
    rhs: &[GenericDA<T>],
    ic: &[GenericDA<T>],
    result: &mut Vec<GenericDA<T>>,
    dim: usize,
) -> Result<()> {
    let (epsilon, num_vars, deriv_targets, deriv_exponents, n, saved_eps) = {
        let rt = get_runtime().context("Flow requires DA to be initialized (call DAINI first)")?;
        (
            // DAEPS drops junk in ordinary arithmetic. The Lie series for a
            // linear field is a scalar exponential, and COSY keeps summing it
            // past a loose DAEPS (1e-14 still prints a full 1/e).
            rt.config.epsilon.min(1e-16),
            rt.config.num_vars,
            rt.deriv_target.clone(),
            rt.deriv_exponent.clone(),
            rt.num_monomials,
            rt.config.epsilon,
        )
    };
    if dim > num_vars {
        bail!(
            "Flow: dim ({}) exceeds number of DA variables ({})",
            dim,
            num_vars
        );
    }
    if rhs.len() < dim {
        bail!("Flow: rhs array has {} elements but dim={}", rhs.len(), dim);
    }
    if ic.is_empty() {
        bail!("Flow: empty initial condition");
    }
    // dim sizes the vector field; a scalar/1-cell ic is a single observable (COSY DAFLO).
    let n_ic = ic.len().min(dim);

    // Multiplies inside the series read DAEPS themselves, so the tight
    // cutoff has to be the live one for the duration of the flow.
    crate::taylor::set_epsilon(epsilon)?;
    let flowed = (|| {
        // COSY gives up with "NO CONVERGENCE AFTER 200 STEPS". Probed
        // against COSY 10.2 (x' = 30x, DAEPS placed between the k-th and
        // (k+1)-th term): a series whose first term below DAEPS is term 201
        // still converges there, one that needs term 202 stops with the error.
        const MAX_TERM: usize = 201;

        for i in 0..n_ic {
            let mut term = ic[i].clone();
            let mut sum = term.clone();
            let mut converged = false;

            for k in 1..=MAX_TERM {
                // term_k = (1/k) · L_f(term_{k-1})
                let lie = lie_derivative_scalar(
                    &term,
                    &rhs[..dim],
                    dim,
                    epsilon,
                    &deriv_targets,
                    &deriv_exponents,
                    n,
                )?;
                let scale = T::one() / T::from_usize(k);
                term = (&lie * scale).context("Flow: scaling failed")?;

                // Check convergence: max |coefficient| in the new term
                let term_norm: f64 = term
                    .nonzero
                    .iter()
                    .map(|&idx| term.coeffs[idx as usize].abs())
                    .fold(0.0f64, f64::max);

                if term_norm < epsilon {
                    converged = true;
                    break;
                }

                sum = (&sum + &term).context("Flow: accumulation failed")?;
            }
            if !converged {
                bail!("$$$ ERROR IN {name}, NO CONVERGENCE AFTER 200 STEPS");
            }

            if let Some(r) = result.get_mut(i) {
                *r = sum;
            } else {
                result.push(sum);
            }
        }
        Ok(())
    })();
    crate::taylor::set_epsilon(saved_eps)?;
    flowed
}

/// DAFLO: Compute the real DA flow of x' = f(x) for time step 1.
///
/// Arguments:
/// - `rhs`: array of DAs representing the vector field f (dim components)
/// - `ic`: initial condition DA array (dim components)
/// - `result`: output DA array (dim components)
/// - `dim`: dimension of the system
pub fn rosy_daflo(
    rhs: &impl crate::AsDaRef,
    ic: &impl crate::AsDaRef,
    result: &mut impl crate::AsDaDst,
    dim: impl crate::IntoF64,
) -> Result<()> {
    let rhs = rhs.as_da_vec();
    let ic = ic.as_da_vec();
    let dim = crate::rosy_as_usize(&dim.into_f64());
    let mut out = result.load_da_vec();
    flow_impl("DAFLO", &rhs, &ic, &mut out, dim)?;
    result.store_da_vec(out);
    Ok(())
}

/// CDFLO: Compute the complex DA flow of x' = f(x) for time step 1.
///
/// Same as DAFLO but with complex DA (CD) coefficients.
pub fn rosy_cdflo(
    rhs: &impl crate::AsCdRef,
    ic: &impl crate::AsCdRef,
    result: &mut impl crate::AsCdDst,
    dim: impl crate::IntoF64,
) -> Result<()> {
    let rhs = rhs.as_cd_vec();
    let ic = ic.as_cd_vec();
    let dim = crate::rosy_as_usize(&dim.into_f64());
    let mut out = result.load_cd_vec();
    flow_impl("CDFLO", &rhs, &ic, &mut out, dim)?;
    result.store_cd_vec(out);
    Ok(())
}

/// DANOW: Compute the order-weighted max norm of a DA variable.
///
/// For each monomial of order k with coefficient c, computes |c| * weight^k.
/// Returns the maximum over all monomials.
pub fn rosy_danow(
    da: &impl crate::AsDaRef,
    weight: impl crate::AsF64,
    result: &mut impl crate::SetF64,
) -> Result<()> {
    let da = da.as_da_vec();
    let weight = weight.as_f64_val();
    let mut best = 0.0;
    if let Some(da) = da.first() {
        let max_order = crate::taylor::get_runtime()
            .map(|rt| rt.config.max_order)
            .unwrap_or(u32::MAX);
        for (monomial, coeff) in da.coeffs_iter() {
            if monomial.total_order as u32 > max_order {
                continue;
            }
            let order = monomial.total_order as f64;
            let weighted = coeff.abs() * weight.powf(order);
            if weighted > best {
                best = weighted;
            }
        }
    }
    result.set_f64(best);
    Ok(())
}

/// CDF2: Apply exp(:f2:) to a CD vector in Floquet variables.
///
/// For each monomial with exponent pairs (a_k, b_k) for conjugate variable pairs,
/// multiplies the coefficient by exp(i * sum_k mu_k * (a_k - b_k))
/// where mu_k are the phase advances (tunes).
pub fn rosy_cdf2(
    input: &impl crate::AsCdRef,
    tune1: impl crate::IntoF64,
    tune2: impl crate::IntoF64,
    tune3: impl crate::IntoF64,
    result: &mut impl crate::AsCdDst,
) -> Result<()> {
    let mut out = result.load_cd_vec();
    cdf2_vec(
        &input.as_cd_vec(),
        tune1.into_f64(),
        tune2.into_f64(),
        tune3.into_f64(),
        &mut out,
    )?;
    result.store_cd_vec(out);
    Ok(())
}

fn cdf2_vec(
    input: &Vec<CD>,
    tune1: f64,
    tune2: f64,
    tune3: f64,
    result: &mut Vec<CD>,
) -> Result<()> {
    let tunes = [tune1, tune2, tune3];
    let rt = get_runtime().context("CDF2 requires DA to be initialized (call DAINI first)")?;
    let num_vars = rt.config.num_vars;

    let n_pairs = num_vars / 2;
    ensure!(
        n_pairs <= 3,
        "CDF2: at most 3 conjugate pairs (6 variables) supported, got {} variables",
        num_vars
    );

    for (idx, cd_in) in input.iter().enumerate() {
        if idx >= result.len() {
            break;
        }
        let mut cd_out = CD::zero();

        for (monomial, coeff) in cd_in.coeffs_iter() {
            // Compute net phase: sum_k mu_k * (e_{2k} - e_{2k+1})
            let mut net_phase = 0.0;
            for k in 0..n_pairs {
                let e_pos = monomial.exponents[2 * k] as f64;
                let e_neg = monomial.exponents[2 * k + 1] as f64;
                net_phase += tunes[k] * (e_pos - e_neg);
            }

            // Multiply coefficient by exp(i * net_phase)
            let rotation = Complex64::new(net_phase.cos(), net_phase.sin());
            cd_out.set_coeff(monomial, coeff * rotation);
        }

        result[idx] = cd_out;
    }

    Ok(())
}

/// COSY's NINT: round half away from zero.
fn nint(x: f64) -> i64 {
    x.round() as i64
}

/// Exponent of variable `k` (0-based) in `monomial`, 0 beyond the DAINI
/// variable count (COSY's DAENC zeroes JJ past NVMAX).
fn exponent_or_zero(monomial: &crate::taylor::Monomial, k: usize, num_vars: usize) -> i64 {
    if k < num_vars {
        monomial.exponents.get(k).copied().unwrap_or(0) as i64
    } else {
        0
    }
}

/// cos(phi) and sin(phi) from the pure-Rust `libm` crate, so CDNF and
/// CDNFDS give the same bits on every platform and in every build: the
/// platform's sin/cos differ in the last bit between macOS and Linux, and an
/// optimised build may merge them into one sincos call whose sin differs
/// again (sin(0.75) on macOS). The last digits of those normal-form factors
/// are rounding noise either way; this only makes them reproducible.
fn cos_sin_separate(phi: f64) -> (f64, f64) {
    (libm::cos(phi), libm::sin(phi))
}

/// Multiply `coeff` by 1/(CCRI + i CCII) the way COSY does: drop the term
/// (None) when |CCRI + i CCII|^2 < teps^2, else multiply by
/// (CCRI - i CCII)/|.|^2.
fn times_inverse(coeff: Complex64, ccri: f64, ccii: f64, teps: f64) -> Option<Complex64> {
    let abs2 = ccri * ccri + ccii * ccii;
    if abs2 < teps * teps {
        return None;
    }
    let ccr = ccri / abs2;
    let cci = -ccii / abs2;
    Some(Complex64::new(
        coeff.re * ccr - coeff.im * cci,
        coeff.im * ccr + coeff.re * cci,
    ))
}

/// CDNF A MU1 MU2 MU3 IRES 3 NRES B: each monomial of the CD A, with
/// exponents n1..n6, times 1/(1 - exp(i*phi)), phi = (n1-n2)*MU1 +
/// (n3-n4)*MU2 + (n5-n6)*MU3 (COSY 10.2, mpi_dafox.f SUBROUTINE CDNF).
/// A monomial is dropped when |1 - exp(i*phi)| is below the DA epsilon
/// (DAEPS), or when its triplet (n1-n2, n3-n4, n5-n6) is one of the first
/// NRES triplets of IRES, triplet I being IRES(1..3, I) (COSY's own copy is
/// dimensioned 3 x 100; a 1-D IRES is read three entries at a time). The sixth argument is that first dimension and
/// must be 3. A CD array is treated element by element.
///
/// (Rosy used to divide by exp(i*phi) - exp(+-i*MU_j), a denominator that
/// depended on the array element, and took other arguments:
/// rosy-team/rosy#123 finding 58. COSY's own CDNF stops for any NRES > 0,
/// because its loop reads IRES through a memory address; Rosy does what
/// the routine's comment says.)
#[allow(clippy::too_many_arguments)]
pub fn rosy_cdnf(
    input: &impl crate::AsCdRef,
    mu1: impl crate::IntoF64,
    mu2: impl crate::IntoF64,
    mu3: impl crate::IntoF64,
    resonances: &impl crate::CdnfResSrc,
    first_dim: impl crate::IntoF64,
    n_resonances: impl crate::IntoF64,
    result: &mut impl crate::AsCdDst,
) -> Result<()> {
    let input = input.as_cd_vec();
    let mus = [mu1.into_f64(), mu2.into_f64(), mu3.into_f64()];
    let first_dim = first_dim.into_f64();
    ensure!(
        nint(first_dim) == 3,
        "$$$ ERROR IN CDNF, WRONG FIRST DIM OF RESONANCE ARRAY (the sixth argument is {}, it must be 3)",
        first_dim
    );
    let n_res = nint(n_resonances.into_f64()).max(0) as usize;
    ensure!(n_res <= 100, "CDNF: at most 100 resonances, got {}", n_res);
    let flat = resonances.to_res_flat();
    ensure!(
        flat.len() >= 3 * n_res,
        "CDNF: {} resonances need {} entries in the resonance array, it has {}",
        n_res,
        3 * n_res,
        flat.len()
    );
    let res: Vec<[i64; 3]> = (0..n_res)
        .map(|i| {
            [
                nint(flat[3 * i]),
                nint(flat[3 * i + 1]),
                nint(flat[3 * i + 2]),
            ]
        })
        .collect();

    let rt = get_runtime().context("CDNF requires DA to be initialized (call DAINI first)")?;
    let num_vars = rt.config.num_vars;
    let eps = rt.config.epsilon;

    let mut out = result.load_cd_vec();
    while out.len() < input.len() {
        out.push(CD::zero());
    }
    for (idx, cd_in) in input.iter().enumerate() {
        let mut cd_out = CD::zero();
        for (monomial, coeff) in cd_in.coeffs_iter() {
            let n: [i64; 3] = std::array::from_fn(|k| {
                exponent_or_zero(&monomial, 2 * k, num_vars)
                    - exponent_or_zero(&monomial, 2 * k + 1, num_vars)
            });
            if res.contains(&n) {
                continue;
            }
            let phi = n[0] as f64 * mus[0] + n[1] as f64 * mus[1] + n[2] as f64 * mus[2];
            let (cos, sin) = cos_sin_separate(phi);
            if let Some(c) = times_inverse(coeff, 1.0 - cos, -sin, eps) {
                cd_out.set_coeff(monomial, c);
            }
        }
        out[idx] = cd_out;
    }
    result.store_cd_vec(out);
    Ok(())
}

/// CDNFDA: Apply Cj operator for non-symplectic normal forms.
///
/// Like CDNF but eigenvalues have |lambda| != 1. Uses separate moduli and arguments.
/// denominator = prod_k(lambda_k^{e_k}) - lambda_coord
pub fn rosy_cdnfda(
    input: &impl crate::AsCdRef,
    moduli: &impl crate::PolvalReSrc,
    arguments: &impl crate::PolvalReSrc,
    coord: impl crate::IntoF64,
    total: impl crate::IntoF64,
    epsilon: impl crate::AsF64,
    result: &mut impl crate::AsCdDst,
) -> Result<()> {
    let input = input.as_cd_vec();
    let moduli = moduli.to_re_vec();
    let arguments = arguments.to_re_vec();
    let coord = crate::rosy_as_usize(&coord.into_f64());
    let total = crate::rosy_as_usize(&total.into_f64());
    let epsilon = epsilon.as_f64_val();
    let mut out = result.load_cd_vec();
    let rt = get_runtime().context("CDNFDA requires DA to be initialized (call DAINI first)")?;
    let num_vars = rt.config.num_vars;

    ensure!(
        coord >= 1 && coord <= total,
        "CDNFDA: coordinate number {} out of range 1..{}",
        coord,
        total
    );

    // Eigenvalue for the target coordinate
    let coord_idx = coord - 1;
    let lambda_coord = if coord_idx < moduli.len() && coord_idx < arguments.len() {
        let r = moduli[coord_idx];
        let theta = arguments[coord_idx];
        Complex64::new(r * theta.cos(), r * theta.sin())
    } else {
        Complex64::new(1.0, 0.0)
    };

    while out.len() < input.len() {
        out.push(CD::zero());
    }
    for (idx, cd_in) in input.iter().enumerate() {
        if idx >= out.len() {
            break;
        }
        let mut cd_out = CD::zero();

        for (monomial, coeff) in cd_in.coeffs_iter() {
            // Compute product of eigenvalues raised to exponent powers
            let mut prod = Complex64::new(1.0, 0.0);
            for k in 0..total.min(num_vars).min(moduli.len()).min(arguments.len()) {
                let exp = monomial.exponents[k] as f64;
                if exp != 0.0 {
                    let r = moduli[k];
                    let theta = arguments[k];
                    let lambda_k = Complex64::new(r * theta.cos(), r * theta.sin());
                    prod *= lambda_k.powf(exp);
                }
            }

            let denominator = prod - lambda_coord;

            if denominator.norm() < epsilon {
                continue; // Resonant — zero out
            }

            let new_coeff = -coeff / denominator;
            cd_out.set_coeff(monomial, new_coeff);
        }

        out[idx] = cd_out;
    }
    result.store_cd_vec(out);

    Ok(())
}

/// CDNFDS A R T TS M EPS B: each monomial of the CD A, with exponents
/// n1..nM, times 1/(1 - exp(i*TS) * prod_j R(j)^nj exp(i*T(j)*nj)), the
/// spin normal-form operator (COSY 10.2, mpi_dafox.f SUBROUTINE CDNFDS).
/// A monomial is dropped when that denominator's modulus is below
/// max(DAEPS, EPS). A CD array is treated element by element.
///
/// (Rosy used to divide by exp(i*TS) - prod: rosy-team/rosy#123 finding
/// 58.)
pub fn rosy_cdnfds(
    input: &impl crate::AsCdRef,
    moduli: &impl crate::PolvalReSrc,
    arguments: &impl crate::PolvalReSrc,
    spin_arg: impl crate::AsF64,
    total: impl crate::IntoF64,
    epsilon: impl crate::AsF64,
    result: &mut impl crate::AsCdDst,
) -> Result<()> {
    let input = input.as_cd_vec();
    let moduli = moduli.to_re_vec();
    let arguments = arguments.to_re_vec();
    let ts = spin_arg.as_f64_val();
    let im = nint(total.into_f64()).max(0) as usize;
    ensure!(
        moduli.len() >= im && arguments.len() >= im,
        "CDNFDS: {} variables need {} moduli and arguments, got {} and {}",
        im,
        im,
        moduli.len(),
        arguments.len()
    );
    let rt = get_runtime().context("CDNFDS requires DA to be initialized (call DAINI first)")?;
    let num_vars = rt.config.num_vars;
    let teps = rt.config.epsilon.max(epsilon.as_f64_val());

    let mut out = result.load_cd_vec();
    while out.len() < input.len() {
        out.push(CD::zero());
    }
    for (idx, cd_in) in input.iter().enumerate() {
        let mut cd_out = CD::zero();
        for (monomial, coeff) in cd_in.coeffs_iter() {
            let mut rrr = 1.0_f64;
            let mut phi = ts;
            for j in 0..im {
                let n = exponent_or_zero(&monomial, j, num_vars);
                phi += arguments[j] * n as f64;
                // r^n by plain repeated multiplication: f64::powi calls the
                // platform's __powidf2, whose rounding differs between
                // libgcc and compiler-rt (last bit).
                for _ in 0..n {
                    rrr *= moduli[j];
                }
            }
            let (cos, sin) = cos_sin_separate(phi);
            let ccri = 1.0 - rrr * cos;
            let ccii = 0.0 - rrr * sin;
            if let Some(c) = times_inverse(coeff, ccri, ccii, teps) {
                cd_out.set_coeff(monomial, c);
            }
        }
        out[idx] = cd_out;
    }
    result.store_cd_vec(out);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::taylor::{cleanup_taylor, init_taylor, set_epsilon};
    use serial_test::serial;

    /// log10 of the k-th term r^k/k! of the flow of x' = r x from x.
    fn log_term(r: f64, k: usize) -> f64 {
        k as f64 * r.log10() - (1..=k).map(|i| (i as f64).log10()).sum::<f64>()
    }

    /// DAFLO of x' = r x for unit time from x, with DAEPS `eps`.
    fn flow(r: f64, eps: f64) -> Result<f64> {
        cleanup_taylor();
        init_taylor(3, 1)?;
        set_epsilon(eps)?;
        let x = DA::variable(1)?;
        let rhs = vec![(&x * r)?];
        let mut out: Vec<DA> = Vec::new();
        let res = rosy_daflo(&rhs, &vec![x], &mut out, 1.0)
            .map(|_| out[0].get_coeff(&crate::taylor::Monomial::variable(0)));
        set_epsilon(crate::taylor::DEFAULT_EPSILON)?;
        cleanup_taylor();
        res
    }

    // Intel COSY 10.2 (probe fx_da_flok.fox): x' = 30x with DAEPS halfway
    // (in log) between the (K-1)-th and K-th term, so the first term below
    // DAEPS is the K-th. K = 198..201 converge to e^30 = 10686474581524.46;
    // K = 202 stops with "$$$ ERROR IN DAFLO, NO CONVERGENCE AFTER 200 STEPS".
    // rosy-team/rosy#123 finding 34.
    fn eps_for_term(k: usize) -> f64 {
        10f64.powf((log_term(30.0, k - 1) + log_term(30.0, k)) / 2.0)
    }

    #[test]
    #[serial]
    fn daflo_converges_when_term_201_is_below_daeps() {
        for k in [198, 200, 201] {
            let v = flow(30.0, eps_for_term(k)).unwrap_or_else(|e| panic!("K={k}: {e}"));
            assert!(
                (v - 30f64.exp()).abs() < 1e-14 * 30f64.exp(),
                "K={k}: {v} != e^30"
            );
        }
    }

    #[test]
    #[serial]
    #[should_panic(expected = "$$$ ERROR IN DAFLO, NO CONVERGENCE AFTER 200 STEPS")]
    fn daflo_reports_no_convergence_when_term_202_is_needed() {
        flow(30.0, eps_for_term(202)).unwrap();
    }

    // COSY's DAINT i F G with i = 0 stops with "$$$ ERROR IN DAINT,
    // VARIABLE NUMBER IS 0" (mpi_dafox.f DAINT; -0.4 rounds to 0); i above
    // the number of variables makes Intel COSY 10.2 crash with "integer
    // divide by zero" (probe fx_daio2_int3.fox), and Rosy stops with a
    // message. The neighbours i = 2 and -2.4 (both x2) work.
    #[test]
    #[serial]
    fn daint_cosy_variable_number() {
        cleanup_taylor();
        init_taylor(3, 2).unwrap();
        let f = DA::variable(1).unwrap();
        let run = |i: f64| {
            let mut g = crate::RosyValue::RE(0.0);
            rosy_daint_cosy(i, &f, &mut g).map(|_| g)
        };
        for i in [0.0, -0.4, 0.4] {
            let e = run(i).unwrap_err().to_string();
            assert_eq!(e, "$$$ ERROR IN DAINT, VARIABLE NUMBER IS 0", "i = {i}");
        }
        for i in [3.0, -3.0, 2.5] {
            let e = run(i).unwrap_err().to_string();
            assert!(
                e.contains("VARIABLE NUMBER 3 IS ABOVE THE NUMBER OF VARIABLES 2"),
                "{e}"
            );
        }
        for i in [2.0, -2.4] {
            let crate::RosyValue::DA(g) = run(i).unwrap() else {
                panic!("DAINT of a DA gives a DA");
            };
            // x1 integrated in x2 is x1 x2.
            assert_eq!(g.coeffs_iter().len(), 1);
            let (m, c) = g.coeffs_iter()[0];
            assert_eq!((m.exponents[0], m.exponents[1], c), (1, 1, 1.0));
        }
        cleanup_taylor();
    }

    // The finding's reproducer: x' = 300x. Rosy returned the 201-term
    // partial sum 9.916e120 (e^300 = 1.94e130) without a message.
    #[test]
    #[serial]
    #[should_panic(expected = "$$$ ERROR IN DAFLO, NO CONVERGENCE AFTER 200 STEPS")]
    fn daflo_300x_does_not_converge() {
        flow(300.0, crate::taylor::DEFAULT_EPSILON).unwrap();
    }

    // COSY 10.2 (probe fx_da_cdflo.fox): CDFLO of x' = 300x stops with
    // "$$$ ERROR IN CDFLO, NO CONVERGENCE AFTER 200 STEPS".
    #[test]
    #[serial]
    fn cdflo_300x_reports_cdflo() {
        cleanup_taylor();
        init_taylor(3, 1).unwrap();
        let x = CD::variable(1).unwrap();
        let rhs = vec![(&x * Complex64::new(300.0, 0.0)).unwrap()];
        let mut out: Vec<CD> = Vec::new();
        let err = rosy_cdflo(&rhs, &vec![x], &mut out, 1.0).unwrap_err();
        cleanup_taylor();
        assert_eq!(
            err.to_string(),
            "$$$ ERROR IN CDFLO, NO CONVERGENCE AFTER 200 STEPS"
        );
    }

    // Control: a convergent flow at the default DAEPS (COSY: e^30).
    #[test]
    #[serial]
    fn daflo_30x_default_eps() {
        let v = flow(30.0, crate::taylor::DEFAULT_EPSILON).unwrap();
        assert_eq!(format!("{v:.2}"), "10686474581524.46");
    }

    // The input and output adapters of the COSY forms (finding 36).
    #[test]
    #[serial]
    fn cosy_form_adapters() {
        use crate::{DaCdDst, DaCdSrc, RosyValue};
        cleanup_taylor();
        init_taylor(3, 2).unwrap();
        // A real input keeps its value and type (DADER gives zero for any
        // real; DASCL/DASGN report its type).
        assert!(matches!(5.0f64.da_cd_value(), RosyValue::RE(x) if x == 5.0));
        let x1 = DA::variable(1).unwrap();
        // A CD variable takes a DA result (as a CD) and a CD result.
        let mut c = CD::zero();
        c.store_da_cd(RosyValue::DA((&x1 * 2.0).unwrap())).unwrap();
        let want = CD::from_da(&(&x1 * 2.0).unwrap());
        assert!(c == want, "{c:?}");
        let cd2 = CD::variable(2).unwrap();
        c.store_da_cd(RosyValue::CD(cd2.clone())).unwrap();
        assert!(c == cd2, "{c:?}");
        let real = c.store_da_cd(RosyValue::RE(1.0)).unwrap_err().to_string();
        // A DA variable cannot take a CD.
        let mut d = DA::zero();
        let cd = d.store_da_cd(RosyValue::CD(cd2)).unwrap_err().to_string();
        cleanup_taylor();
        assert!(
            real.contains("RE result cannot be stored in a CD"),
            "{real}"
        );
        assert!(cd.contains("CD result cannot be stored in a DA"), "{cd}");
    }

    // COSY 10.2: DAINT 0 F G stops with "$$$ ERROR IN DAINT, VARIABLE
    // NUMBER IS 0"; DAINT 3 F G with two variables crashes COSY (integer
    // divide by zero, probe fx_da_errdaint3fg.fox). Rosy reports both as
    // errors; the first and last valid numbers work.
    #[test]
    #[serial]
    fn daint_variable_number_out_of_range_is_an_error() {
        cleanup_taylor();
        init_taylor(3, 2).unwrap();
        let mut f = vec![DA::variable(1).unwrap()];
        let zero = rosy_daint(&mut f.clone(), 0.0);
        let three = rosy_daint(&mut f.clone(), 3.0);
        let one = rosy_daint(&mut f.clone(), 1.0);
        let two = rosy_daint(&mut f, 2.0);
        cleanup_taylor();
        assert!(zero.unwrap_err().to_string().contains("out of range"));
        assert!(three.unwrap_err().to_string().contains("out of range"));
        assert!(one.is_ok() && two.is_ok());
    }

    /// A = x1 + x2 + x3 in six variables, for the CDNF argument checks.
    fn cdnf_input() -> CD {
        let mut a = CD::variable(1).unwrap();
        a = (&a + &CD::variable(2).unwrap()).unwrap();
        (&a + &CD::variable(3).unwrap()).unwrap()
    }

    fn cdnf_with(first_dim: f64, res: Vec<f64>, n_res: f64) -> Result<CD> {
        let mut out = CD::zero();
        rosy_cdnf(
            &cdnf_input(),
            0.125,
            0.25,
            0.375,
            &res,
            first_dim,
            n_res,
            &mut out,
        )?;
        Ok(out)
    }

    // COSY 10.2 (probe fx_normal_cdnf_err.fox): `CDNF A 0.1 0.2 0.3 RES 2 0
    // Q` stops with "$$$ ERROR IN CDNF, WRONG FIRST DIM OF RESONANCE ARRAY"
    // (mpi_dafox.f: IF(NINT(CC(NBEG(IJRES))).NE.3)). NINT rounds half away
    // from zero, so 2.5 and 3.49 are 3 and pass; 2.49 and 3.5 stop.
    // rosy-team/rosy#123 finding 58.
    #[test]
    #[serial]
    fn cdnf_first_dim_must_round_to_3() {
        cleanup_taylor();
        init_taylor(3, 6).unwrap();
        let r: Vec<_> = [2.0, 2.49, 2.5, 3.0, 3.49, 3.5, 4.0]
            .into_iter()
            .map(|d| cdnf_with(d, vec![], 0.0).map(|q| q.coeffs_iter().len()))
            .collect();
        cleanup_taylor();
        for (i, d) in [2.0, 2.49, 3.5, 4.0].iter().enumerate() {
            let e = r[[0, 1, 5, 6][i]].as_ref().unwrap_err().to_string();
            assert!(
                e.starts_with("$$$ ERROR IN CDNF, WRONG FIRST DIM OF RESONANCE ARRAY"),
                "{d}: {e}"
            );
        }
        for i in [2, 3, 4] {
            assert_eq!(*r[i].as_ref().unwrap(), 3, "case {i}");
        }
    }

    // NRES triplets need 3*NRES entries (COSY reads IRES(1..3, 1..NRES);
    // its own loop is broken, see rosy_cdnf). Five entries are too few for
    // two resonances, six are enough: (1,0,0) drops x1, (0,1,0) drops x3;
    // with NRES = 1 only x1 goes. NRES 101 is over COSY's 3 x 100 copy.
    #[test]
    #[serial]
    fn cdnf_resonance_array_length() {
        cleanup_taylor();
        init_taylor(3, 6).unwrap();
        let short = cdnf_with(3.0, vec![1.0, 0.0, 0.0, 0.0, 1.0], 2.0);
        let two =
            cdnf_with(3.0, vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.0], 2.0).map(|q| q.coeffs_iter().len());
        let one =
            cdnf_with(3.0, vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.0], 1.0).map(|q| q.coeffs_iter().len());
        let none = cdnf_with(3.0, vec![1.0, 0.0, 0.0], -1.0).map(|q| q.coeffs_iter().len());
        let over = cdnf_with(3.0, vec![9.0; 303], 101.0);
        let hundred = cdnf_with(3.0, vec![9.0; 300], 100.0).map(|q| q.coeffs_iter().len());
        cleanup_taylor();
        assert!(short.unwrap_err().to_string().contains("need 6 entries"));
        assert_eq!(two.unwrap(), 1);
        assert_eq!(one.unwrap(), 2);
        assert_eq!(none.unwrap(), 3);
        assert!(over.unwrap_err().to_string().contains("at most 100"));
        assert_eq!(hundred.unwrap(), 3);
    }

    // CDNFDS reads R(1..M) and T(1..M): fewer than M entries is an error
    // in Rosy (COSY would read whatever variable follows the array).
    #[test]
    #[serial]
    fn cdnfds_needs_m_moduli_and_arguments() {
        cleanup_taylor();
        init_taylor(3, 4).unwrap();
        let a = CD::variable(1).unwrap();
        let four = vec![1.0; 4];
        let mut out = CD::zero();
        let five = rosy_cdnfds(&a, &four, &four, 0.1, 5.0, 1e-3, &mut out);
        let ok = rosy_cdnfds(&a, &four, &vec![0.5; 4], 0.1, 4.0, 1e-3, &mut out)
            .map(|_| out.coeffs_iter());
        cleanup_taylor();
        assert!(five.unwrap_err().to_string().contains("5 variables need 5"));
        // 1/(1 - e^{0.6i}) = 0.5 + 1.6963...i (x1: TS + T(1) = 0.6).
        let ok = ok.unwrap();
        assert_eq!(ok.len(), 1);
        let c = ok[0].1;
        let want =
            Complex64::new(1.0, 0.0) / (Complex64::new(1.0, 0.0) - Complex64::from_polar(1.0, 0.6));
        assert!((c - want).norm() < 1e-14, "{c} vs {want}");
    }

    /// Runs DACODE after `DAINI order nv` (with DANOTW `weights` if given,
    /// and DANOT `cut` if given) and returns the rows, or the error text.
    fn dacode(
        order: u32,
        nv: usize,
        weights: Option<Vec<u32>>,
        cut: Option<u32>,
        params: Vec<f64>,
        size: usize,
        mut out: Vec<crate::RosyValue>,
    ) -> std::result::Result<Vec<crate::RosyValue>, String> {
        cleanup_taylor();
        if let Some(w) = weights {
            crate::taylor::set_weight_vector(w).unwrap();
        }
        init_taylor(order, nv).unwrap();
        if let Some(c) = cut {
            crate::taylor::set_truncation_order(c).unwrap();
        }
        let r = rosy_dacode(&params, size, &mut out).map(|_| out);
        cleanup_taylor();
        r.map_err(|e| e.to_string())
    }

    fn cells(n: usize) -> Vec<crate::RosyValue> {
        vec![crate::RosyValue::RE(-7.0); n]
    }

    fn show(v: &[crate::RosyValue]) -> Vec<String> {
        v.iter()
            .map(|x| match x {
                crate::RosyValue::VE(e) => e.iter().map(|x| format!("{x}")).collect(),
                crate::RosyValue::RE(x) => format!("{x}"),
                other => format!("{other:?}"),
            })
            .collect()
    }

    // Intel COSY 10.2, probes fx_monomial_num*.fox, fx_monomial_rd.fox and
    // fx_monomial_w.fox (rosy-team/rosy#123 finding 37): DACODE gives
    // COSY's numbering, one VE per element (a RE for one variable); the
    // elements after the last monomial stay as they were.
    #[test]
    #[serial]
    fn dacode_gives_cosy_numbering() {
        let r = dacode(3, 2, None, None, vec![3.0, 2.0], 10, cells(11)).unwrap();
        assert_eq!(
            show(&r),
            [
                "00", "10", "20", "30", "01", "11", "21", "02", "12", "03", "-7"
            ]
        );
        let r = dacode(5, 1, None, None, vec![5.0, 1.0], 6, cells(6)).unwrap();
        assert_eq!(show(&r), ["0", "1", "2", "3", "4", "5"]);
        let r = dacode(1, 6, None, None, vec![1.0, 6.0], 7, cells(7)).unwrap();
        assert_eq!(
            show(&r),
            [
                "000000", "100000", "010000", "001000", "000100", "000010", "000001"
            ]
        );
        // DANOT does not change the numbering or the setup DACHK wants
        // (COSY: DAINI 3 3, DANOT 2, DACODE 3&3: R(13) = 011, R(20) = 003).
        let r = dacode(3, 3, None, Some(2), vec![3.0, 3.0], 20, cells(20)).unwrap();
        assert_eq!(show(&r)[12], "011");
        assert_eq!(show(&r)[19], "003");
        // DANOTW 1 2 1, DAINI 4 3: the setup carries the weights.
        let r = dacode(
            4,
            3,
            Some(vec![1, 2, 1]),
            None,
            vec![4.0, 3.0, 1.0, 2.0, 1.0],
            22,
            cells(22),
        )
        .unwrap();
        assert_eq!(
            show(&r)[..10],
            [
                "000", "100", "200", "020", "300", "120", "400", "220", "040", "001"
            ]
        );
        assert_eq!(show(&r)[21], "004");
    }

    // COSY: "$$$ ERROR IN DACODE, ARRAY LENGTH (2ND ARGUMENT) NOT ENOUGH.
    // NEED 28" for DAINI 2 6 and length 27 (fx_monomial_rd.fox); DACHK's
    // "DAINI SETUP INCOMPATIBLE" and "DA WEIGHT MISMATCHES" (dafox.f).
    #[test]
    #[serial]
    fn dacode_errors_like_cosy() {
        let e = dacode(2, 6, None, None, vec![2.0, 6.0], 27, cells(40)).unwrap_err();
        assert!(e.contains("not enough, need 28"), "{e}");
        assert!(dacode(2, 6, None, None, vec![2.0, 6.0], 28, cells(28)).is_ok());
        let e = dacode(2, 6, None, None, vec![2.0, 6.0], 28, cells(27)).unwrap_err();
        assert!(e.contains("27 elements but 28"), "{e}");
        let e = dacode(3, 2, None, None, vec![2.0, 2.0], 10, cells(10)).unwrap_err();
        assert!(e.contains("DAINI setup incompatible"), "{e}");
        let e = dacode(3, 2, None, None, vec![3.0, 3.0], 10, cells(10)).unwrap_err();
        assert!(e.contains("DAINI setup incompatible"), "{e}");
        let e = dacode(3, 2, None, None, vec![3.0], 10, cells(10)).unwrap_err();
        assert!(e.contains("must be a vector"), "{e}");
        let e = dacode(
            4,
            3,
            Some(vec![1, 2, 1]),
            None,
            vec![4.0, 3.0],
            22,
            cells(22),
        )
        .unwrap_err();
        assert!(e.contains("weight mismatches"), "{e}");
        let e = dacode(3, 2, None, None, vec![3.0, 2.0, 1.0, 2.0], 10, cells(10)).unwrap_err();
        assert!(e.contains("weight mismatches"), "{e}");
    }

    /// DACODE after `DAINI order nv` into the destination `dst`.
    fn dacode_into<D: crate::DacodeDst>(
        order: u32,
        nv: usize,
        mut dst: D,
    ) -> std::result::Result<D, String> {
        cleanup_taylor();
        init_taylor(order, nv).unwrap();
        let r = rosy_dacode(&vec![order as f64, nv as f64], 100, &mut dst).map(|_| dst);
        cleanup_taylor();
        r.map_err(|e| e.to_string())
    }

    // The destination shapes (Intel COSY 10.2, fx_monomial_m5.fox,
    // fx_monomial_m6.fox, fx_monomial_num1.fox): COSY makes element k a VE
    // of the exponents, a RE with one variable, and stops with "ERROR IN
    // DACODE, 3RD ARGUMENT IS NOT ARRAY" for a destination that is not an
    // array. Typed rows: an empty one (a VE array element) grows to one
    // entry per variable, a longer one (a 2-D RE row) keeps its entries
    // after the last variable.
    #[test]
    #[serial]
    fn dacode_destinations() {
        use crate::RosyValue as V;
        let rows = vec![vec![], vec![-7.0; 3], vec![-7.0; 2], vec![-7.0; 2]];
        let r: Vec<Vec<f64>> = dacode_into(1, 2, rows).unwrap();
        assert_eq!(
            r,
            [
                vec![0.0, 0.0],
                vec![1.0, 0.0, -7.0],
                vec![0.0, 1.0],
                vec![-7.0, -7.0]
            ]
        );
        let rows = vec![vec![], vec![V::RE(-7.0); 3], vec![V::RE(-7.0); 2]];
        let r: Vec<Vec<V>> = dacode_into(1, 2, rows).unwrap();
        assert_eq!(
            format!("{r:?}"),
            format!(
                "{:?}",
                [
                    vec![V::RE(0.0), V::RE(0.0)],
                    vec![V::RE(1.0), V::RE(0.0), V::RE(-7.0)],
                    vec![V::RE(0.0), V::RE(1.0)]
                ]
            )
        );
        // One variable: RE elements, not one-element VEs.
        let r: Vec<V> = dacode_into(2, 1, cells(4)).unwrap();
        assert_eq!(
            format!("{r:?}"),
            format!("{:?}", [V::RE(0.0), V::RE(1.0), V::RE(2.0), V::RE(-7.0)])
        );
        // Two variables: VE elements.
        let r: Vec<V> = dacode_into(1, 2, cells(3)).unwrap();
        assert_eq!(
            format!("{r:?}"),
            format!(
                "{:?}",
                [
                    V::VE(vec![0.0, 0.0]),
                    V::VE(vec![1.0, 0.0]),
                    V::VE(vec![0.0, 1.0])
                ]
            )
        );
        // An untyped (ANY) cell holding an array is filled; one holding a
        // number is not an array.
        let r = dacode_into(1, 1, V::Arr(cells(2))).unwrap();
        assert_eq!(
            format!("{r:?}"),
            format!("{:?}", V::Arr(vec![V::RE(0.0), V::RE(1.0)]))
        );
        let e = dacode_into(1, 1, V::RE(5.0)).unwrap_err();
        assert!(e.contains("3rd argument must be an array"), "{e}");
    }
}
