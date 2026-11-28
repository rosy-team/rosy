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

/// DACODE: Decode monomial indices into exponent arrays.
///
/// For each monomial index m (0-based internally, 1-based in ROSY), writes the
/// exponent vector into `result[m]`. The `params` vector should contain at least
/// `[order, num_vars]` for validation against the current DAINI setup.
///
/// `result` is a 2D RE array: `result[m][v]` = exponent of variable v+1 in monomial m.
/// DACODE with the parameter array and the result matrix typed or untyped.
pub fn rosy_dacode(
    params: &impl crate::PolvalReSrc,
    size: usize,
    result: &mut impl crate::ReMatDst,
) -> Result<()> {
    let mut out = result.load_re_mat();
    dacode_vec(&params.to_re_vec(), size, &mut out)?;
    result.store_re_mat(out);
    Ok(())
}

fn dacode_vec(params: &Vec<f64>, size: usize, result: &mut Vec<Vec<f64>>) -> Result<()> {
    let (num_monomials, num_vars, monomial_list) = {
        let rt =
            get_runtime().context("DACODE requires DA to be initialized (call DAINI first)")?;
        (
            rt.num_monomials,
            rt.config.num_vars,
            rt.monomial_list.clone(),
        )
    };

    // Validate params against current setup
    if params.len() >= 2 {
        let p_order = params[0] as u32;
        let p_vars = params[1] as usize;
        let rt = get_runtime()?;
        if p_order != rt.config.max_order {
            bail!(
                "DACODE: params order ({}) does not match current DA order ({})",
                p_order,
                rt.config.max_order
            );
        }
        if p_vars != num_vars {
            bail!(
                "DACODE: params num_vars ({}) does not match current DA num_vars ({})",
                p_vars,
                num_vars
            );
        }
    }

    let count = size.min(num_monomials).min(result.len());

    for m in 0..count {
        let mono = &monomial_list[m];
        let inner = &mut result[m];
        let vlen = inner.len().min(num_vars);
        for v in 0..vlen {
            inner[v] = mono.exponents[v] as f64;
        }
    }

    Ok(())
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

/// cos(phi) and sin(phi) from two separate libm calls. An optimised build
/// would otherwise merge them into one sincos call, whose sin differs from
/// sin's in the last bit on macOS (sin(0.75)), so `rosy run` and
/// `rosy build -r` would print different last digits.
fn cos_sin_separate(phi: f64) -> (f64, f64) {
    (phi.cos(), std::hint::black_box(phi).sin())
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
                rrr *= moduli[j].powi(n as i32);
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
}
