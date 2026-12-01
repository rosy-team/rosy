//! Global configuration and precomputed runtime tables for Taylor series computations.
//!
//! `init_taylor()` builds the monomial ordering, index mappings, and (when feasible)
//! the N×N multiplication index table. All tables are immutable after init; only
//! `epsilon` and `max_order` can be changed at runtime via `set_epsilon()` /
//! `set_truncation_order()`.

use anyhow::{Context, Result, bail};
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::RwLock;

use super::{DAINI_EPSILON, DEFAULT_EPSILON, MAX_VARS, Monomial, monomial::enumerate_monomials};

/// Scalar configuration for Taylor series computations.
#[derive(Debug, Clone, Copy)]
pub struct TaylorConfig {
    /// Maximum order of polynomials (can be changed by DANOT)
    pub max_order: u32,
    /// Number of variables
    pub num_vars: usize,
    /// Epsilon threshold for coefficient truncation (can be changed by DAEPS)
    pub epsilon: f64,
}

impl TaylorConfig {
    pub fn new(max_order: u32, num_vars: usize, epsilon: f64) -> Result<Self> {
        if num_vars > MAX_VARS {
            bail!(
                "Number of variables ({}) exceeds maximum ({})",
                num_vars,
                MAX_VARS
            );
        }
        Ok(Self {
            max_order,
            num_vars,
            epsilon,
        })
    }
}

/// Sentinel value in `mult_table` indicating the product exceeds `init_order`.
pub const MULT_INVALID: u32 = u32::MAX;

/// Maximum memory (bytes) for the multiplication index table.
/// Above this threshold, DA multiply falls back to on-the-fly index computation.
const MAX_MULT_TABLE_BYTES: usize = 256 * 1024 * 1024;

/// Sentinel value for invalid derivative/integral targets (target monomial doesn't exist or exceeds order).
pub const DERIV_INVALID: u32 = u32::MAX;

/// Precomputed runtime tables for fast DA operations.
///
/// Built once at `init_taylor()` time. The multiplication table enables
/// O(1) product-index lookup instead of runtime exponent addition + hash.
pub struct TaylorRuntime {
    /// Mutable configuration (epsilon and max_order can change via DAEPS/DANOT)
    pub config: TaylorConfig,
    /// The order used when building the mult_table
    pub init_order: u32,
    /// Total number of monomials: C(max_order + num_vars, num_vars)
    pub num_monomials: usize,
    /// Index → Monomial mapping (graded lexicographic order)
    pub monomial_list: Vec<Monomial>,
    /// Monomial → Index mapping (for set_coeff, get_coeff, division)
    pub monomial_index: FxHashMap<Monomial, u32>,
    /// Index → total_order (fast lookup for DANOT truncation checks)
    pub monomial_orders: Vec<u8>,
    /// Flat-index of each variable's monomial: `variable_indices[v]` = index of x\_{v+1}
    pub variable_indices: [u32; MAX_VARS],
    /// Multiplication index table: `mult_table[i * num_monomials + j]` = index of
    /// monomial_i × monomial_j, or `MULT_INVALID` if the product exceeds init_order.
    /// `None` when num_monomials is too large for a table (falls back to on-the-fly).
    pub mult_table: Option<Vec<u32>>,
    /// Precomputed derivative target indices: `deriv_target[v * num_monomials + k]` =
    /// flat index of the monomial obtained by decrementing exponent `v` of monomial `k`,
    /// or `DERIV_INVALID` if exponent `v` is 0.
    pub deriv_target: Vec<u32>,
    /// Precomputed derivative exponents: `deriv_exponent[v * num_monomials + k]` =
    /// the exponent of variable `v` in monomial `k` (the multiplier for differentiation).
    pub deriv_exponent: Vec<u8>,
    /// Precomputed integral target indices: `integ_target[v * num_monomials + k]` =
    /// flat index of the monomial obtained by incrementing exponent `v` of monomial `k`,
    /// or `DERIV_INVALID` if the result would exceed init_order.
    pub integ_target: Vec<u32>,
    /// First monomial index of each total order. `degree_offset[d]..degree_offset[d+1]`
    /// is the homogeneous block of degree `d`. Length is `init_order + 2`
    /// (`degree_offset[init_order + 1] == num_monomials`).
    pub degree_offset: Vec<usize>,
    /// POLVAL / Horner factorization: monomial `k` = monomial `horner_parent[k]`
    /// times variable `horner_var[k]` (0-based). `horner_parent[0] = 0`.
    /// Parent always has a strictly smaller flat index (graded order).
    pub horner_parent: Vec<u32>,
    pub horner_var: Vec<u8>,
    /// Every `(i, j, k)` with monomial_i × monomial_j = monomial_k within
    /// `init_order`, sorted by the order of `k`, then `i`, then `j`. Empty when
    /// there is no `mult_table`. A product of two dense series walks this
    /// list instead of all `n*n` index pairs.
    pub dense_pairs: Vec<[u32; 3]>,
    /// `dense_pairs[..dense_prefix[o]]` are the pairs whose product has order `<= o`.
    pub dense_prefix: Vec<usize>,
    /// Start of each run of `dense_pairs` that shares one `k`, plus a final
    /// end offset. `dense_groups[..=dense_group_prefix[o]]` covers order `<= o`.
    pub dense_groups: Vec<u32>,
    pub dense_group_prefix: Vec<usize>,
    /// `dense_pairs[t]` packed as `i | j << 16`, for the multiply's inner loop.
    pub dense_ij: Vec<u32>,
    /// Output index `k` of each group in `dense_groups`.
    pub dense_group_k: Vec<u32>,
    /// `quot_table[g * n + m]` is the `d` with `g * d == m`, or
    /// `MULT_INVALID`. Division walks it instead of hashing exponent
    /// differences. Built only when it is small.
    pub quot_table: Option<Vec<u32>>,
    /// DAFSET filter: `filter_mask[k]` is true when monomial `k` survives
    /// DAFILT and DA/CD multiplication. `None` when filtering is off, so a
    /// multiplication pays one branch for it.
    pub filter_mask: Option<Vec<bool>>,
    /// The monomials of order at most the momentary DANOT order are the
    /// first `order_limit` (the list is graded); `usize::MAX` when the
    /// orders are not sorted and each term's order must be looked up.
    /// COSY's copy ([`super::da::DA::cosy_cut`]) uses it on every
    /// assignment and array read.
    pub order_limit: usize,
}

impl TaylorRuntime {
    /// [`TaylorRuntime::order_limit`] for truncation order `max_order`.
    fn compute_order_limit(&self, max_order: u32) -> usize {
        let orders = &self.monomial_orders;
        if orders.windows(2).all(|w| w[0] <= w[1]) {
            orders.partition_point(|&o| o as u32 <= max_order)
        } else {
            usize::MAX
        }
    }
}

/// What COSY's copy ([`super::da::DA::cosy_cut`]) needs, kept apart from
/// the runtime so the check on every assignment and array read is one
/// thread-local load. A series is unchanged by the copy when it has
/// `num_monomials` coefficients, every term index is below `order_limit`
/// and (for a DA) every coefficient is kept at `epsilon`. `check_order` and
/// `check_eps` say whether any series can fail the first or the last test.
#[derive(Clone, Copy)]
pub struct CopyParams {
    pub num_monomials: usize,
    pub order_limit: usize,
    pub epsilon: f64,
    /// DANOT is below the highest order in effect since DAINI, or a series
    /// was read raw: a series may hold a term above DANOT.
    pub check_order: bool,
    /// DAEPS is above the lowest value in effect since DAINI, or a series
    /// was read raw: a DA may hold a coefficient below DAEPS.
    pub check_eps: bool,
    max_order: u32,
    high_order: u32,
    low_eps: f64,
    raw: bool,
}

impl CopyParams {
    fn settle(&mut self) {
        self.check_order = self.raw || self.max_order < self.high_order;
        self.check_eps = self.raw || !(self.epsilon <= self.low_eps);
    }
}

thread_local! {
    static COPY_PARAMS: std::cell::Cell<Option<CopyParams>> = const { std::cell::Cell::new(None) };
    /// The part of [`CopyParams`] every check reads, in one word:
    /// bit 0 `check_order`, bit 1 `check_eps`, bits 2..33 `num_monomials`,
    /// bits 33.. `order_limit` (all ones when it is `usize::MAX`).
    static COPY_HOT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// [`CopyParams`] of this thread's runtime, `None` before DAINI.
#[inline(always)]
pub fn copy_params() -> Option<CopyParams> {
    COPY_PARAMS.with(|c| c.get())
}

/// The packed word of [`COPY_HOT`]; 0 (nothing to check) before DAINI.
#[inline(always)]
pub fn copy_hot() -> u64 {
    COPY_HOT.with(|c| c.get())
}

fn store_copy_params(p: Option<CopyParams>) {
    COPY_PARAMS.with(|c| c.set(p));
    let hot = match p {
        Some(p) if p.num_monomials < (1 << 31) => {
            let limit = if p.order_limit < (1 << 31) {
                p.order_limit as u64
            } else {
                (1u64 << 31) - 1
            };
            (p.check_order as u64)
                | ((p.check_eps as u64) << 1)
                | ((p.num_monomials as u64) << 2)
                | (limit << 33)
        }
        // Too large to pack: always take the full check.
        Some(_) => 3,
        None => 0,
    };
    COPY_HOT.with(|c| c.set(hot));
}

fn update_copy_params(f: impl FnOnce(&mut CopyParams)) {
    if let Some(mut p) = copy_params() {
        f(&mut p);
        p.settle();
        store_copy_params(Some(p));
    }
}

/// A series was made from stored cells (READM, READB, an MPI exchange)
/// rather than computed: it may hold terms above DANOT or below DAEPS, so
/// COSY's copy checks every series from now until the next DAINI.
pub fn note_raw_series() {
    update_copy_params(|p| p.raw = true);
}

/// Read guard wrapper that dereferences directly to `TaylorRuntime`.
pub struct RuntimeRef(Rc<TaylorRuntime>);

impl std::ops::Deref for RuntimeRef {
    type Target = TaylorRuntime;
    #[inline]
    fn deref(&self) -> &TaylorRuntime {
        &self.0
    }
}

// One runtime per thread. Every DA operation looks it up, and a global
// RwLock cost two atomics per lookup. A Rosy program runs DA on one thread
// (MPI ranks are processes), so a thread-local Rc is enough.
thread_local! {
    static TAYLOR_RUNTIME: RefCell<Option<Rc<TaylorRuntime>>> = const { RefCell::new(None) };
}

/// Mutable access for DAEPS / DANOT. No `RuntimeRef` may be alive, the same
/// rule the RwLock enforced by deadlocking.
fn with_runtime_mut<R>(f: impl FnOnce(&mut TaylorRuntime) -> Result<R>) -> Result<R> {
    TAYLOR_RUNTIME.with(|cell| {
        let mut slot = cell.borrow_mut();
        let rc = slot
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("Taylor system not initialized"))?;
        let rt =
            Rc::get_mut(rc).ok_or_else(|| anyhow::anyhow!("Taylor runtime is still borrowed"))?;
        f(rt)
    })
}

/// Weight vector set by DANOTW. Each element is the "cost" of one power of the
/// corresponding variable. `None` means unweighted (all weights = 1).
/// Consumed and cleared by the next `init_taylor()` call.
static WEIGHT_VECTOR: RwLock<Option<Vec<u32>>> = RwLock::new(None);

/// Set the per-variable weight vector (called by DANOTW transpiled code).
/// Weights must all be ≥ 1.
pub fn set_weight_vector(weights: Vec<u32>) -> Result<()> {
    for (i, &w) in weights.iter().enumerate() {
        if w < 1 {
            anyhow::bail!(
                "DANOTW: weight for variable {} is {} — weights must be positive integers ≥ 1",
                i + 1,
                w
            );
        }
    }
    let mut guard = WEIGHT_VECTOR
        .write()
        .map_err(|e| anyhow::anyhow!("Failed to acquire weight vector lock: {}", e))?;
    *guard = Some(weights);
    Ok(())
}

/// DANOTW: the first `size` entries of `weights` are the weights of x1,
/// x2, ... (a VE, an array, or an untyped cell). Variables past `size` get
/// weight 1 at DAINI, as in COSY.
pub fn rosy_danotw(weights: &impl crate::PolvalReSrc, size: usize) -> Result<()> {
    let w: Vec<u32> = weights
        .to_re_vec()
        .into_iter()
        .take(size)
        .map(|v| v as u32)
        .collect();
    set_weight_vector(w)
}

/// Take and clear the weight vector (consumed by init_taylor).
fn take_weight_vector() -> Result<Option<Vec<u32>>> {
    let mut guard = WEIGHT_VECTOR
        .write()
        .map_err(|e| anyhow::anyhow!("Failed to acquire weight vector lock: {}", e))?;
    Ok(guard.take())
}

/// Monomials kept by the DAFSET filter: those with a nonzero coefficient in
/// the first component of the template. `None` means filtering is off. It
/// outlives DAINI, as in COSY 10.2 (checked against COSY, although the
/// manual says DAINI turns it off); the live mask is
/// [`TaylorRuntime::filter_mask`].
static FILTER_MONOMIALS: RwLock<Option<Vec<Monomial>>> = RwLock::new(None);

/// Set the DAFSET filter from its template DA vector, or turn it off
/// (`None`). COSY applies it in DAFILT and in every DA and CD
/// multiplication (manual A.4, DAFSET).
pub fn set_filter_da(template: Option<Vec<super::da::DA<f64>>>) -> Result<()> {
    let monomials = match template {
        None => None,
        Some(t) => {
            let rt = get_runtime().context("DAFSET requires DA to be initialized")?;
            // Every stored nonzero coefficient counts, also one below the
            // current DAEPS (COSY 10.2: a 1e-12 term of the template still
            // passes after DAEPS 1e-10).
            Some(t.first().map_or_else(Vec::new, |d| {
                d.nonzero
                    .iter()
                    .filter(|&&k| d.coeffs[k as usize] != 0.0)
                    .map(|&k| rt.monomial_list[k as usize])
                    .collect()
            }))
        }
    };
    *FILTER_MONOMIALS
        .write()
        .map_err(|e| anyhow::anyhow!("Failed to acquire filter lock: {}", e))? = monomials.clone();
    if is_initialized() {
        with_runtime_mut(|rt| {
            rt.filter_mask =
                build_filter_mask(monomials.as_deref(), &rt.monomial_index, rt.num_monomials);
            Ok(())
        })?;
    }
    Ok(())
}

fn build_filter_mask(
    monomials: Option<&[Monomial]>,
    index: &FxHashMap<Monomial, u32>,
    n: usize,
) -> Option<Vec<bool>> {
    let monomials = monomials?;
    let mut mask = vec![false; n];
    for m in monomials {
        if let Some(&k) = index.get(m) {
            mask[k as usize] = true;
        }
    }
    Some(mask)
}

/// Initialize the Taylor series system and precompute runtime tables.
///
/// Must be called before any DA/CD operations. Builds:
/// - Monomial enumeration in graded lexicographic order
/// - Monomial → flat-index mapping
/// - N×N multiplication index table (when memory permits)
///
/// # Arguments
/// * `max_order` - Maximum order of Taylor expansions
/// * `num_vars` - Number of variables (≤ MAX_VARS)
/// The truncation epsilon last set by DAEPS, kept across DAINI.
static CURRENT_EPSILON: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(DEFAULT_EPSILON.to_bits());

/// Back to a fresh process: no DANOTW weights, no DAFSET filter, default
/// DAEPS. (The DA runtime itself is per thread and set by DAINI.)
pub fn reset_globals() {
    *WEIGHT_VECTOR.write().unwrap_or_else(|p| p.into_inner()) = None;
    *FILTER_MONOMIALS.write().unwrap_or_else(|p| p.into_inner()) = None;
    CURRENT_EPSILON.store(
        DEFAULT_EPSILON.to_bits(),
        std::sync::atomic::Ordering::Relaxed,
    );
    DAINI_DONE.store(false, std::sync::atomic::Ordering::Relaxed);
}

pub fn init_taylor(max_order: u32, num_vars: usize) -> Result<usize> {
    if is_initialized() {
        bail!("Taylor system already initialized. Call cleanup_taylor() first.");
    }

    // DAEPS outlives DAINI, as in COSY. PHAD sets 1e-100 in its integrator
    // and then re-initializes for the FMM.
    let epsilon = f64::from_bits(CURRENT_EPSILON.load(std::sync::atomic::Ordering::Relaxed));
    let config = TaylorConfig::new(max_order, num_vars, epsilon)?;

    // Consume the weight vector (set by DANOTW, if any)
    let weights = take_weight_vector()?;
    // Trim to num_vars (extra weights ignored per spec). Variables past the
    // end of a short weight vector get weight 1, as in COSY.
    let weights: Option<Vec<u32>> = weights.map(|w| {
        let mut w: Vec<u32> = w.into_iter().take(num_vars).collect();
        w.resize(num_vars, 1);
        w
    });

    // Build monomial list in graded lexicographic order
    let monomial_list = enumerate_monomials(max_order, num_vars as u32, weights.as_deref());
    let num_monomials = monomial_list.len();

    // Build reverse index: Monomial → flat index
    let mut monomial_index = FxHashMap::with_capacity_and_hasher(num_monomials, Default::default());
    for (i, mono) in monomial_list.iter().enumerate() {
        monomial_index.insert(*mono, i as u32);
    }

    // Build order lookup table
    let monomial_orders: Vec<u8> = monomial_list.iter().map(|m| m.total_order).collect();

    // Build variable index lookup
    // With weights, variable v has internal exponent w_v (not 1)
    let mut variable_indices = [0u32; MAX_VARS];
    for v in 0..num_vars {
        let w = weights.as_ref().map_or(1u8, |ws| ws[v] as u8);
        let mut exponents = [0u8; MAX_VARS];
        exponents[v] = w;
        let mono = Monomial::new(exponents);
        variable_indices[v] = *monomial_index.get(&mono)
            .unwrap_or_else(|| panic!(
                "BUG: variable monomial x{} (weight={}) missing from enumeration (order={}, nvars={})",
                v + 1, w, max_order, num_vars
            ));
    }

    // Build multiplication table (if it fits in memory)
    let table_bytes = (num_monomials as u128) * (num_monomials as u128) * 4;
    let mult_table = if table_bytes <= MAX_MULT_TABLE_BYTES as u128 {
        let n = num_monomials;
        let mut table = vec![MULT_INVALID; n * n];
        for i in 0..n {
            let row = i * n;
            for j in 0..n {
                let product = monomial_list[i].multiply(&monomial_list[j]);
                if product.within_order(max_order) {
                    if let Some(&idx) = monomial_index.get(&product) {
                        table[row + j] = idx;
                    }
                }
            }
        }
        Some(table)
    } else {
        None
    };
    let (dense_pairs, dense_prefix) = match &mult_table {
        Some(table) => {
            let n = num_monomials;
            let mut pairs: Vec<[u32; 3]> = Vec::new();
            for i in 0..n {
                for j in 0..n {
                    let k = table[i * n + j];
                    if k != MULT_INVALID {
                        pairs.push([i as u32, j as u32, k]);
                    }
                }
            }
            // Same order of accumulation into each `k` as the sparse loop.
            // Each `k` is one contiguous run, so the multiply can keep its sum
            // in a register.
            pairs.sort_by_key(|&[i, j, k]| (monomial_orders[k as usize], k, i, j));
            let top = monomial_orders.iter().copied().max().unwrap_or(0) as usize;
            let mut prefix = vec![0usize; top + 2];
            for o in 0..prefix.len() {
                prefix[o] =
                    pairs.partition_point(|&[_, _, k]| (monomial_orders[k as usize] as usize) <= o);
            }
            (pairs, prefix)
        }
        None => (Vec::new(), Vec::new()),
    };
    let mut dense_groups: Vec<u32> = Vec::new();
    for (t, p) in dense_pairs.iter().enumerate() {
        if t == 0 || dense_pairs[t - 1][2] != p[2] {
            dense_groups.push(t as u32);
        }
    }
    let dense_group_prefix: Vec<usize> = dense_prefix
        .iter()
        .map(|&end| dense_groups.partition_point(|&g| (g as usize) < end))
        .collect();
    let dense_group_k: Vec<u32> = dense_groups
        .iter()
        .map(|&g| dense_pairs[g as usize][2])
        .collect();
    dense_groups.push(dense_pairs.len() as u32);
    // A dense table only exists for n <= ~8k monomials, so i and j fit 16 bits.
    let dense_ij: Vec<u32> = if num_monomials <= u16::MAX as usize {
        dense_pairs.iter().map(|&[i, j, _]| i | (j << 16)).collect()
    } else {
        Vec::new()
    };
    let quot_table = match &mult_table {
        Some(table) if num_monomials * num_monomials * 4 <= 64 << 20 => {
            let n = num_monomials;
            let mut quot = vec![MULT_INVALID; n * n];
            for g in 0..n {
                for d in 0..n {
                    let m = table[g * n + d];
                    if m != MULT_INVALID {
                        quot[g * n + m as usize] = d as u32;
                    }
                }
            }
            Some(quot)
        }
        _ => None,
    };

    // Build precomputed derivative/integral index tables (#19 + #21).
    // For each variable v and monomial index k, precompute:
    //   deriv_target[v*N+k]  = index of monomial with one power of x_v removed
    //   deriv_exponent[v*N+k] = the power of x_v in monomial k (the multiplier)
    //   integ_target[v*N+k]  = index of monomial with one power of x_v added
    // Under DANOTW one power of x_v is stored as exponent w_v, so a power
    // is w_v exponent steps and the power itself is exponents[v] / w_v.
    let table_size = num_vars * num_monomials;
    let mut deriv_target = vec![DERIV_INVALID; table_size];
    let mut deriv_exponent = vec![0u8; table_size];
    let mut integ_target = vec![DERIV_INVALID; table_size];

    for v in 0..num_vars {
        let base = v * num_monomials;
        let unit = weights.as_ref().map_or(1u8, |ws| ws[v] as u8);
        for k in 0..num_monomials {
            let mono = &monomial_list[k];
            let exp_v = mono.exponents[v];
            deriv_exponent[base + k] = exp_v / unit;

            // Derivative target: remove one power of x_v
            if exp_v >= unit {
                let mut new_exp = mono.exponents;
                new_exp[v] -= unit;
                let new_mono = Monomial::new(new_exp);
                if let Some(&idx) = monomial_index.get(&new_mono) {
                    deriv_target[base + k] = idx;
                }
            }

            // Integral target: add one power of x_v
            let mut new_exp = mono.exponents;
            new_exp[v] = new_exp[v].saturating_add(unit);
            let new_mono = Monomial::new(new_exp);
            if new_mono.within_order(max_order) {
                if let Some(&idx) = monomial_index.get(&new_mono) {
                    integ_target[base + k] = idx;
                }
            }
        }
    }

    let degree_offset = build_degree_offset(&monomial_orders, num_monomials, max_order);

    // Monomial k = parent * x_v, with parent at a strictly smaller index.
    // Subtract one factor of variable v (its unit exponent, which is the
    // DANOTW weight when weights are in use).
    let mut horner_parent = vec![0u32; num_monomials];
    let mut horner_var = vec![0u8; num_monomials];
    for k in 1..num_monomials {
        let mono = &monomial_list[k];
        let mut chosen = false;
        for v in (0..num_vars).rev() {
            let unit_exp = monomial_list[variable_indices[v] as usize].exponents[v];
            if unit_exp == 0 || mono.exponents[v] < unit_exp {
                continue;
            }
            let mut new_exp = mono.exponents;
            new_exp[v] -= unit_exp;
            let parent_mono = Monomial::new(new_exp);
            if let Some(&idx) = monomial_index.get(&parent_mono) {
                horner_parent[k] = idx;
                horner_var[k] = v as u8;
                chosen = true;
                break;
            }
        }
        if !chosen {
            for v in (0..num_vars).rev() {
                let t = deriv_target[v * num_monomials + k];
                if t != DERIV_INVALID {
                    horner_parent[k] = t;
                    horner_var[k] = v as u8;
                    break;
                }
            }
        }
    }

    let filter_mask = {
        let guard = FILTER_MONOMIALS
            .read()
            .map_err(|e| anyhow::anyhow!("Failed to acquire filter lock: {}", e))?;
        build_filter_mask(guard.as_deref(), &monomial_index, num_monomials)
    };

    let runtime = TaylorRuntime {
        config,
        init_order: max_order,
        num_monomials,
        monomial_list,
        monomial_index,
        monomial_orders,
        variable_indices,
        mult_table,
        deriv_target,
        deriv_exponent,
        integ_target,
        degree_offset,
        horner_parent,
        horner_var,
        dense_pairs,
        dense_prefix,
        dense_groups,
        dense_group_prefix,
        dense_ij,
        dense_group_k,
        quot_table,
        filter_mask,
        order_limit: usize::MAX,
    };
    let mut runtime = runtime;
    runtime.order_limit = runtime.compute_order_limit(runtime.config.max_order);
    let p = CopyParams {
        num_monomials: runtime.num_monomials,
        order_limit: runtime.order_limit,
        epsilon: runtime.config.epsilon,
        check_order: false,
        check_eps: false,
        max_order: runtime.config.max_order,
        high_order: runtime.config.max_order,
        low_eps: runtime.config.epsilon,
        raw: false,
    };
    store_copy_params(Some(p));
    TAYLOR_RUNTIME.with(|cell| *cell.borrow_mut() = Some(Rc::new(runtime)));

    Ok(num_monomials)
}

fn build_degree_offset(monomial_orders: &[u8], num_monomials: usize, max_order: u32) -> Vec<usize> {
    let max_o = max_order as usize;
    let mut degree_offset = vec![num_monomials; max_o + 2];
    degree_offset[0] = 0;
    let mut cur = 0u8;
    for (i, &ord) in monomial_orders.iter().enumerate() {
        while cur < ord {
            cur += 1;
            let d = cur as usize;
            if d < degree_offset.len() {
                degree_offset[d] = i;
            }
        }
    }
    let last = monomial_orders.last().copied().unwrap_or(0) as usize;
    for d in (last + 1)..degree_offset.len() {
        degree_offset[d] = num_monomials;
    }
    degree_offset
}

/// Print the DA addressing arrays (monomial index → exponents mapping).
///
/// This is the Rosy equivalent of COSY's DAINI debug dump (3rd argument nonzero).
/// For each monomial index, prints the exponents in a tabular format.
pub fn dump_addressing_arrays() -> Result<()> {
    let rt = get_runtime().context("Cannot dump addressing arrays: DA not initialized")?;
    eprintln!("    ARRAY SETUP DONE, BEGIN PRINTING");
    eprintln!("    {:>6}  {:>6}  EXPONENTS", "INDEX", "ORDER");
    for (i, mono) in rt.monomial_list.iter().enumerate() {
        let exps: Vec<String> = mono.exponents[..rt.config.num_vars]
            .iter()
            .map(|e| format!("{}", e))
            .collect();
        eprintln!(
            "    {:>6}  {:>6}  {}",
            i + 1,
            mono.total_order,
            exps.join(" ")
        );
    }
    Ok(())
}

/// Get a read-locked reference to the runtime tables.
///
/// The returned `RuntimeRef` holds a read lock for its lifetime.
/// In single-threaded Rosy programs, this has no contention.
#[inline]
pub fn get_runtime() -> Result<RuntimeRef> {
    match TAYLOR_RUNTIME.with(|cell| cell.borrow().clone()) {
        Some(rc) => Ok(RuntimeRef(rc)),
        None => bail!("Taylor system not initialized. Call init_taylor() first."),
    }
}

/// Get the current Taylor configuration (convenience wrapper).
pub fn get_config() -> Result<TaylorConfig> {
    let rt = get_runtime()?;
    Ok(rt.config)
}

/// Set the epsilon value for coefficient truncation.
///
/// # Returns
/// The previous epsilon value
pub fn set_epsilon(epsilon: f64) -> Result<f64> {
    with_runtime_mut(|rt| {
        let old = rt.config.epsilon;
        rt.config.epsilon = epsilon;
        // A raised (or NaN) DAEPS can make a clean series unclean.
        update_copy_params(|p| {
            p.epsilon = epsilon;
            if epsilon < p.low_eps {
                p.low_eps = epsilon;
            }
        });
        CURRENT_EPSILON.store(epsilon.to_bits(), std::sync::atomic::Ordering::Relaxed);
        Ok(old)
    })
}

/// Set the momentary truncation order for DA/CD computations (DANOT).
///
/// Cannot exceed the order used at initialization.
///
/// # Returns
/// The previous truncation order
pub fn set_truncation_order(order: u32) -> Result<u32> {
    with_runtime_mut(|rt| {
        if order > rt.init_order {
            bail!(
                "Cannot set truncation order ({}) above init order ({})",
                order,
                rt.init_order
            );
        }
        let old = rt.config.max_order;
        rt.config.max_order = order;
        rt.order_limit = rt.compute_order_limit(order);
        let limit = rt.order_limit;
        update_copy_params(|p| {
            p.max_order = order;
            p.high_order = p.high_order.max(order);
            p.order_limit = limit;
        });
        Ok(old)
    })
}

/// Set by the program's first DAINI (the runtime itself is set up before
/// the program starts, so `is_initialized` cannot tell).
static DAINI_DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Called by every DAINI statement: EPSMIN reports COSY's post-DAINI value
/// from then on. The program's first DAINI also sets DAEPS to COSY's
/// default, [`DAINI_EPSILON`], over any DAEPS given before it, as COSY's
/// does; a later DAINI keeps DAEPS.
pub fn note_daini() {
    if !DAINI_DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        CURRENT_EPSILON.store(
            DAINI_EPSILON.to_bits(),
            std::sync::atomic::Ordering::Relaxed,
        );
    }
}

/// EPSMIN: the smallest number COSY reports as representable. Intel COSY
/// 10.2 gives 1e-99 before the first DAINI and 2^-1013 =
/// 1.139237815555687e-305 after it (DAINI computes it: mpi_dafox.f
/// EPSMAC = RINMIN; probe fx_normal_epsmin1.fox). Rosy used to give
/// f64::MIN_POSITIVE = 2^-1022 always (rosy-team/rosy#123 finding 37).
pub fn rosy_epsmin() -> f64 {
    if DAINI_DONE.load(std::sync::atomic::Ordering::Relaxed) {
        f64::from_bits((1023 - 1013) << 52)
    } else {
        1e-99
    }
}

/// Check if Taylor system is initialized.
pub fn is_initialized() -> bool {
    TAYLOR_RUNTIME.with(|cell| cell.borrow().is_some())
}

/// Clean up the Taylor system (for re-initialization).
pub fn cleanup_taylor() {
    TAYLOR_RUNTIME.with(|cell| *cell.borrow_mut() = None);
    store_copy_params(None);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serial_test::serial;

    #[test]
    fn test_config_creation() {
        let cfg = TaylorConfig::new(10, 3, 1e-15).unwrap();
        assert_eq!(cfg.max_order, 10);
        assert_eq!(cfg.num_vars, 3);
        assert_eq!(cfg.epsilon, 1e-15);
    }

    #[test]
    fn test_config_too_many_vars() {
        let result = TaylorConfig::new(10, super::super::MAX_VARS + 1, 1e-15);
        assert!(result.is_err());
    }

    #[test]
    #[serial]
    fn test_global_init() {
        cleanup_taylor();

        assert!(!is_initialized());

        init_taylor(5, 2).unwrap();
        assert!(is_initialized());

        let cfg = get_config().unwrap();
        assert_eq!(cfg.max_order, 5);
        assert_eq!(cfg.num_vars, 2);

        // Check runtime tables
        let rt = get_runtime().unwrap();
        // C(5+2, 2) = 21 monomials for order 5, 2 vars
        assert_eq!(rt.num_monomials, 21);
        assert_eq!(rt.monomial_list.len(), 21);
        assert!(rt.mult_table.is_some());
        let table = rt.mult_table.as_ref().unwrap();
        assert_eq!(table.len(), 21 * 21);

        // Constant monomial is at index 0
        assert_eq!(rt.monomial_list[0], Monomial::constant());
        // Variable indices are populated
        assert!(rt.variable_indices[0] > 0); // x1 is not the constant
        assert!(rt.variable_indices[1] > 0); // x2 is not the constant
        // C(d+1, 1) monomials of degree d in 2 vars: offsets 0,1,3,6,10,15,21
        assert_eq!(&rt.degree_offset, &[0, 1, 3, 6, 10, 15, 21]);

        drop(rt);
        cleanup_taylor();
        assert!(!is_initialized());
    }

    #[test]
    #[serial]
    fn test_mult_table_correctness() {
        cleanup_taylor();
        init_taylor(3, 2).unwrap();

        let rt = get_runtime().unwrap();
        let table = rt.mult_table.as_ref().unwrap();
        let n = rt.num_monomials;

        // Verify: for every valid (i,j), table[i*n+j] gives the correct product index
        for i in 0..n {
            for j in 0..n {
                let product = rt.monomial_list[i].multiply(&rt.monomial_list[j]);
                let k = table[i * n + j];
                if product.within_order(3) {
                    assert_ne!(
                        k, MULT_INVALID,
                        "Product of monomials {} and {} should be valid",
                        i, j
                    );
                    assert_eq!(rt.monomial_list[k as usize], product);
                } else {
                    assert_eq!(
                        k, MULT_INVALID,
                        "Product of monomials {} and {} should be INVALID",
                        i, j
                    );
                }
            }
        }

        drop(rt);
        cleanup_taylor();
    }

    #[test]
    #[serial]
    fn test_danot_cannot_exceed_init_order() {
        cleanup_taylor();
        init_taylor(5, 2).unwrap();

        // Can reduce
        let old = set_truncation_order(3).unwrap();
        assert_eq!(old, 5);

        // Can restore
        let old = set_truncation_order(5).unwrap();
        assert_eq!(old, 3);

        // Cannot exceed
        let result = set_truncation_order(6);
        assert!(result.is_err());

        cleanup_taylor();
    }
}
