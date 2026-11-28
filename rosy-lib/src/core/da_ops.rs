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

/// CDNF: Apply 1/(1-exp(:f2:)) to a CD vector — homological equation solver.
///
/// For each monomial, divides by the resonance denominator (1 - exp(i*net_phase)).
/// Terms with small denominators (resonant terms) are zeroed out.
pub fn rosy_cdnf(
    input: &impl crate::AsCdRef,
    tune1: impl crate::IntoF64,
    tune2: impl crate::IntoF64,
    tune3: impl crate::IntoF64,
    resonances: &impl crate::PolvalReSrc,
    res_dims: &impl crate::PolvalReSrc,
    n_resonances: usize,
    result: &mut impl crate::AsCdDst,
) -> Result<()> {
    let mut out = result.load_cd_vec();
    cdnf_vec(
        &input.as_cd_vec(),
        tune1.into_f64(),
        tune2.into_f64(),
        tune3.into_f64(),
        &resonances.to_re_vec(),
        &res_dims.to_re_vec(),
        n_resonances,
        &mut out,
    )?;
    result.store_cd_vec(out);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn cdnf_vec(
    input: &Vec<CD>,
    tune1: f64,
    tune2: f64,
    tune3: f64,
    resonances: &Vec<f64>,
    res_dims: &Vec<f64>,
    n_resonances: usize,
    result: &mut Vec<CD>,
) -> Result<()> {
    let tunes = [tune1, tune2, tune3];
    let rt = get_runtime().context("CDNF requires DA to be initialized (call DAINI first)")?;
    let num_vars = rt.config.num_vars;
    let n_pairs = num_vars / 2;
    let epsilon = rt.config.epsilon;

    for (idx, cd_in) in input.iter().enumerate() {
        if idx >= result.len() {
            break;
        }
        let mut cd_out = CD::zero();
        // Which conjugate pair does this component belong to?
        let comp_pair = idx / 2;
        let comp_sign = if idx % 2 == 0 { 1.0 } else { -1.0 };

        for (monomial, coeff) in cd_in.coeffs_iter() {
            // Compute net phase: sum_k mu_k * (e_{2k} - e_{2k+1})
            let mut net_phase = 0.0;
            for k in 0..n_pairs {
                let e_pos = monomial.exponents[2 * k] as f64;
                let e_neg = monomial.exponents[2 * k + 1] as f64;
                net_phase += tunes[k] * (e_pos - e_neg);
            }

            // The denominator for the j-th component:
            // exp(i * net_phase) - exp(i * comp_sign * mu_j)
            let comp_mu = if comp_pair < n_pairs {
                tunes[comp_pair]
            } else {
                0.0
            };
            let eig_phase = comp_sign * comp_mu;

            let numerator_phase = Complex64::new(net_phase.cos(), net_phase.sin());
            let eigenvalue = Complex64::new(eig_phase.cos(), eig_phase.sin());
            let denominator = numerator_phase - eigenvalue;

            // Check for resonance: if denominator is too small, zero out
            // Resonances are stored flat: each resonance is n_pairs entries long
            let is_resonant = denominator.norm() < epsilon || {
                let mut resonant = false;
                let mut offset = 0usize;
                for r in 0..n_resonances {
                    let dim = if r < res_dims.len() {
                        res_dims[r] as usize
                    } else {
                        n_pairs
                    };
                    let mut matches = true;
                    for k in 0..dim.min(n_pairs) {
                        let diff =
                            monomial.exponents[2 * k] as i64 - monomial.exponents[2 * k + 1] as i64;
                        if offset + k < resonances.len() && diff != resonances[offset + k] as i64 {
                            matches = false;
                            break;
                        }
                    }
                    if matches {
                        resonant = true;
                        break;
                    }
                    offset += dim;
                }
                resonant
            };

            if is_resonant {
                // Resonant term — zero in the output (stays in the normal form)
                continue;
            }

            let new_coeff = -coeff / denominator;
            cd_out.set_coeff(monomial, new_coeff);
        }

        result[idx] = cd_out;
    }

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

/// CDNFDS: Apply Sj operator for spin normal forms.
///
/// Like CDNFDA but the target eigenvalue is lambda_spin = exp(i * spin_argument).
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
    let spin_arg = spin_arg.as_f64_val();
    let total = crate::rosy_as_usize(&total.into_f64());
    let epsilon = epsilon.as_f64_val();
    let mut out = result.load_cd_vec();
    let rt = get_runtime().context("CDNFDS requires DA to be initialized (call DAINI first)")?;
    let num_vars = rt.config.num_vars;

    let lambda_spin = Complex64::new(spin_arg.cos(), spin_arg.sin());

    while out.len() < input.len() {
        out.push(CD::zero());
    }
    for (idx, cd_in) in input.iter().enumerate() {
        if idx >= out.len() {
            break;
        }
        let mut cd_out = CD::zero();

        for (monomial, coeff) in cd_in.coeffs_iter() {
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

            let denominator = prod - lambda_spin;

            if denominator.norm() < epsilon {
                continue;
            }

            let new_coeff = -coeff / denominator;
            cd_out.set_coeff(monomial, new_coeff);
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
