//! DA (Differential Algebra) — Flat-array Taylor series with free-list pool allocator.
//!
//! All hot-path operations are O(K) where K = number of non-zero terms.
//! A thread-local free-list recycles DA coefficient arrays — after the first
//! loop iteration, subsequent iterations allocate zero times.
//!
//! Invariant: entries NOT in the `nonzero` list are ALWAYS zero.
//! This is maintained by all operations and by the pool's clear-on-return.

use anyhow::{Context, Result};
use num_complex::Complex64;
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::fmt;
use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub};

use super::config::{CopyParams, MULT_INVALID, TaylorRuntime, copy_hot, copy_params, get_runtime};
use super::{MAX_VARS, Monomial};

/// Was a SCRLEN reservation for each operator result, released before the
/// operator returned, so nothing ever read it. Three thread-local accesses
/// per DA op for no effect; kept as a no-op so call sites stay readable.
#[inline(always)]
fn account_result_temp(_n: usize) {}

// ============================================================================
// Coefficient trait + pool
// ============================================================================

pub trait DACoefficient:
    Clone
    + Copy
    + Add<Output = Self>
    + Sub<Output = Self>
    + Mul<Output = Self>
    + Div<Output = Self>
    + AddAssign
    + MulAdd
    + Neg<Output = Self>
    + PartialEq
    + fmt::Debug
    + fmt::Display
{
    fn zero() -> Self;
    fn one() -> Self;
    fn from_usize(n: usize) -> Self;
    fn abs(&self) -> f64;

    /// The size COSY compares with DAEPS: `|c|` for a DA coefficient,
    /// `|re| + |im|` for a CD one (mpi_dafox.f CDPAC, CDACD, CDMCM).
    fn cosy_size(&self) -> f64;

    /// Whether an operation's result keeps this coefficient. COSY skips a
    /// term only when its size is below DAEPS (`IF(ABS(C).LT.EPS)` in DAPAC,
    /// DAADA, DAMRE, DADRE, DACOP...), so a coefficient exactly at DAEPS
    /// stays. An exact zero is never stored (COSY stores it only under
    /// `DAEPS 0`).
    #[inline(always)]
    fn kept(&self, eps: f64) -> bool {
        let a = self.cosy_size();
        !(a < eps) && a != 0.0
    }

    /// True for DA coefficients, false for CD ones. COSY's copy of a DA
    /// (DACOP, on every assignment and array lookup) drops terms below
    /// DAEPS; its copy of a CD (CDCOP) only cuts the order.
    const REAL: bool;

    /// Whether COSY's copy leaves the coefficient array `c` (all `n` of a
    /// series, zero outside its term list) unchanged: zero from `limit` on
    /// (no term above DANOT) and, for a DA, no nonzero entry below `eps`.
    /// One branch-free pass ([`DA::cosy_clean`]).
    #[inline]
    fn copy_clean_dense(c: &[Self], limit: usize, eps: f64) -> bool {
        let (head, tail) = c.split_at(limit);
        let mut bad = false;
        for x in tail {
            bad |= x.cosy_size() != 0.0;
        }
        if Self::REAL {
            for x in head {
                let a = x.cosy_size();
                bad |= (a < eps) & (a != 0.0);
            }
        }
        !bad
    }
    /// Get a zeroed Vec from the thread-local free list, or allocate fresh.
    fn pool_alloc(n: usize) -> Vec<Self>;
    /// Return a Vec to the thread-local free list for reuse.
    fn pool_return(v: Vec<Self>);

    /// Coefficients and an empty nonzero list (room for `cap`) together.
    #[inline]
    fn pool_alloc_da(n: usize, cap: usize) -> (Vec<Self>, Vec<u32>) {
        (Self::pool_alloc(n), nz_alloc(cap))
    }
    /// Give back both buffers of a dropped DA.
    #[inline]
    fn pool_return_da(v: Vec<Self>, nz: Vec<u32>) {
        Self::pool_return(v);
        nz_return(nz);
    }
}

// ── f64 pool ────────────────────────────────────────────────────────────────

/// Free lists for `f64` coefficient arrays and for nonzero lists (shared by
/// every coefficient type). One const thread-local, so an operator touches
/// thread-local storage once to allocate and once to drop.
struct DaPool {
    f64s: Vec<Vec<f64>>,
    nz: Vec<Vec<u32>>,
}

thread_local! {
    static DA_POOL: std::cell::UnsafeCell<DaPool> = const {
        std::cell::UnsafeCell::new(DaPool { f64s: Vec::new(), nz: Vec::new() })
    };
    static BITSET_POOL: RefCell<Vec<Vec<u64>>> = const { RefCell::new(Vec::new()) };
}

/// Run `f` on the pool. `f` must not call back into the pool.
#[inline(always)]
fn with_da_pool<R>(f: impl FnOnce(&mut DaPool) -> R) -> Option<R> {
    // SAFETY: single thread, and no closure passed here re-enters the pool.
    DA_POOL.try_with(|cell| f(unsafe { &mut *cell.get() })).ok()
}

#[inline(always)]
fn take_f64s(pool: &mut DaPool, n: usize) -> Vec<f64> {
    while let Some(v) = pool.f64s.pop() {
        if v.len() == n {
            return v; // zeroed on return
        }
        // Wrong size (DAINI changed parameters): drop it.
    }
    vec![0.0; n]
}

#[inline(always)]
fn take_nz(pool: &mut DaPool, cap: usize) -> Vec<u32> {
    let mut v = pool.nz.pop().unwrap_or_default();
    v.clear();
    if v.capacity() < cap {
        v.reserve(cap);
    }
    v
}

#[inline(always)]
fn give_nz(pool: &mut DaPool, v: Vec<u32>) {
    if v.capacity() != 0 && pool.nz.len() < 4096 {
        pool.nz.push(v);
    }
}

/// An empty nonzero list with room for `cap` entries, reused from a
/// thread-local pool. Growing a fresh `Vec` by `push` cost a malloc and two
/// or three reallocs per DA operation; for PHAD's 9-term SIMO series that
/// was about a third of each add or multiply.
#[inline]
pub(crate) fn nz_alloc(cap: usize) -> Vec<u32> {
    with_da_pool(|p| take_nz(p, cap)).unwrap_or_else(|| Vec::with_capacity(cap))
}

#[inline]
pub(crate) fn nz_return(v: Vec<u32>) {
    if v.capacity() == 0 {
        return;
    }
    with_da_pool(|p| give_nz(p, v));
}

/// Copy of a nonzero list in a pooled buffer.
#[inline]
pub(crate) fn nz_copy(src: &[u32]) -> Vec<u32> {
    let mut v = nz_alloc(src.len());
    v.extend_from_slice(src);
    v
}

/// Words a bitset keeps on the stack. 8 words cover 512 monomials, which is
/// every DA PHAD's SIMO integrator and FMM use.
const INLINE_BITSET_WORDS: usize = 8;

/// A zeroed bitset. Small ones live on the stack; a pooled `Vec` cost two
/// thread-local lookups and a clear per DA add, subtract, or multiply.
pub(crate) enum Bitset {
    Inline([u64; INLINE_BITSET_WORDS], usize),
    Heap(Vec<u64>),
}

impl std::ops::Deref for Bitset {
    type Target = [u64];
    #[inline]
    fn deref(&self) -> &[u64] {
        match self {
            Bitset::Inline(w, n) => &w[..*n],
            Bitset::Heap(v) => v,
        }
    }
}

impl std::ops::DerefMut for Bitset {
    #[inline]
    fn deref_mut(&mut self) -> &mut [u64] {
        match self {
            Bitset::Inline(w, n) => &mut w[..*n],
            Bitset::Heap(v) => v,
        }
    }
}

/// Get a zeroed bitset: on the stack when small, else from the pool.
#[inline]
pub(crate) fn bitset_pool_alloc(words: usize) -> Bitset {
    if words <= INLINE_BITSET_WORDS {
        return Bitset::Inline([0; INLINE_BITSET_WORDS], words);
    }
    Bitset::Heap(BITSET_POOL.with(|pool| {
        let mut pool = pool.borrow_mut();
        while let Some(v) = pool.pop() {
            if v.len() == words {
                return v;
            }
        }
        vec![0u64; words]
    }))
}

/// Return a pooled bitset after clearing it. Stack bitsets just drop.
#[inline]
pub(crate) fn bitset_pool_return(b: Bitset) {
    let Bitset::Heap(mut v) = b else {
        return;
    };
    if v.is_empty() {
        return;
    }
    for w in v.iter_mut() {
        *w = 0;
    }
    let _ = BITSET_POOL.try_with(|pool| pool.borrow_mut().push(v));
}

impl DACoefficient for f64 {
    #[inline(always)]
    fn zero() -> Self {
        0.0
    }
    #[inline(always)]
    fn one() -> Self {
        1.0
    }
    #[inline(always)]
    fn from_usize(n: usize) -> Self {
        n as f64
    }
    #[inline(always)]
    fn abs(&self) -> f64 {
        f64::abs(*self)
    }
    #[inline(always)]
    fn cosy_size(&self) -> f64 {
        f64::abs(*self)
    }
    const REAL: bool = true;
    #[inline]
    fn copy_clean_dense(c: &[Self], limit: usize, eps: f64) -> bool {
        // On the bits: |x| is the bits without the sign, and for |x| and a
        // positive eps (not NaN) the integer order is the size order. A
        // NaN coefficient is kept, as COSY's `.LT.` test keeps it.
        let (head, tail) = c.split_at(limit);
        const MAG: u64 = !(1u64 << 63);
        let mut nz = 0u64;
        for x in tail {
            nz |= x.to_bits() & MAG;
        }
        if !(eps > 0.0) {
            return nz == 0;
        }
        let e = eps.to_bits();
        let mut bad = 0u64;
        for x in head {
            let a = x.to_bits() & MAG;
            bad |= ((a != 0) & (a < e)) as u64;
        }
        nz == 0 && bad == 0
    }

    #[inline]
    fn pool_alloc(n: usize) -> Vec<Self> {
        with_da_pool(|p| take_f64s(p, n)).unwrap_or_else(|| vec![0.0; n])
    }

    #[inline]
    fn pool_return(v: Vec<Self>) {
        if v.is_empty() {
            return;
        }
        with_da_pool(|p| p.f64s.push(v));
    }

    #[inline]
    fn pool_alloc_da(n: usize, cap: usize) -> (Vec<Self>, Vec<u32>) {
        with_da_pool(|p| (take_f64s(p, n), take_nz(p, cap)))
            .unwrap_or_else(|| (vec![0.0; n], Vec::with_capacity(cap)))
    }

    #[inline]
    fn pool_return_da(v: Vec<Self>, nz: Vec<u32>) {
        with_da_pool(|p| {
            if !v.is_empty() {
                p.f64s.push(v);
            }
            give_nz(p, nz);
        });
    }
}

// ── Complex64 pool ──────────────────────────────────────────────────────────

thread_local! {
    static C64_POOL: RefCell<Vec<Vec<Complex64>>> = const { RefCell::new(Vec::new()) };
}

impl DACoefficient for Complex64 {
    #[inline(always)]
    fn zero() -> Self {
        Complex64::new(0.0, 0.0)
    }
    #[inline(always)]
    fn one() -> Self {
        Complex64::new(1.0, 0.0)
    }
    #[inline(always)]
    fn from_usize(n: usize) -> Self {
        Complex64::new(n as f64, 0.0)
    }
    #[inline(always)]
    fn abs(&self) -> f64 {
        self.norm()
    }
    #[inline(always)]
    fn cosy_size(&self) -> f64 {
        self.re.abs() + self.im.abs()
    }
    const REAL: bool = false;

    fn pool_alloc(n: usize) -> Vec<Self> {
        C64_POOL.with(|pool| {
            let mut pool = pool.borrow_mut();
            while let Some(v) = pool.pop() {
                if v.len() == n {
                    return v;
                }
            }
            vec![Complex64::new(0.0, 0.0); n]
        })
    }

    fn pool_return(v: Vec<Self>) {
        if v.is_empty() {
            return;
        }
        C64_POOL.with(|pool| pool.borrow_mut().push(v));
    }
}

// ── FMA trait ───────────────────────────────────────────────────────────────

pub trait MulAdd {
    fn mul_add(self, a: Self, b: Self) -> Self;
}

impl MulAdd for f64 {
    #[inline(always)]
    fn mul_add(self, a: Self, b: Self) -> Self {
        fmadd(self, a, b)
    }
}

/// `x*y + z`. A hardware FMA when the target has one. Otherwise a separate
/// multiply and add: `f64::mul_add` without the `fma` target feature calls a
/// software routine, and that call dominated DA products on generic x86-64.
#[inline(always)]
pub fn fmadd(x: f64, y: f64, z: f64) -> f64 {
    #[cfg(any(target_feature = "fma", target_arch = "aarch64"))]
    {
        f64::mul_add(x, y, z)
    }
    #[cfg(not(any(target_feature = "fma", target_arch = "aarch64")))]
    {
        x * y + z
    }
}

impl MulAdd for Complex64 {
    #[inline(always)]
    fn mul_add(self, a: Self, b: Self) -> Self {
        self * a + b
    }
}

// ============================================================================
// DA struct
// ============================================================================

/// Generic Taylor polynomial with flat-array storage, non-zero tracking,
/// and free-list pool allocation.
///
/// Invariant: `coeffs[i] == T::zero()` for all `i` NOT in `nonzero`.
pub struct DA<T: DACoefficient> {
    pub coeffs: Vec<T>,
    pub nonzero: Vec<u32>,
}

// Manual Clone: allocates from pool, copies only nonzero entries — O(K)
impl<T: DACoefficient> Clone for DA<T> {
    fn clone(&self) -> Self {
        let n = self.coeffs.len();
        if n == 0 {
            return Self {
                coeffs: Vec::new(),
                nonzero: Vec::new(),
            };
        }
        // Copy every stored term. DANOT truncates results of operations,
        // it does not erase coefficients already sitting in a value.
        // COSY still differentiates a stored x^2 after DANOT 1.
        let (mut coeffs, mut nonzero) = T::pool_alloc_da(n, self.nonzero.len());
        for &i in &self.nonzero {
            coeffs[i as usize] = self.coeffs[i as usize];
        }
        Self {
            coeffs,
            nonzero: {
                nonzero.extend_from_slice(&self.nonzero);
                nonzero
            },
        }
    }
}

// Drop: clear nonzero entries O(K) and return array to pool
impl<T: DACoefficient> Drop for DA<T> {
    fn drop(&mut self) {
        if self.coeffs.is_empty() {
            return;
        }
        // Restore invariant: zero out entries we used
        for &i in &self.nonzero {
            self.coeffs[i as usize] = T::zero();
        }
        let v = std::mem::take(&mut self.coeffs);
        T::pool_return_da(v, std::mem::take(&mut self.nonzero));
    }
}

impl<T: DACoefficient> PartialEq for DA<T> {
    fn eq(&self, other: &Self) -> bool {
        if self.nonzero.len() != other.nonzero.len() {
            return false;
        }
        for &i in &self.nonzero {
            if self.coeffs[i as usize] != other.coeffs[i as usize] {
                return false;
            }
        }
        for &i in &other.nonzero {
            if self.coeffs[i as usize] != other.coeffs[i as usize] {
                return false;
            }
        }
        true
    }
}

// ============================================================================
// Basic methods
// ============================================================================

// Default delegates to zero(); requires the Taylor runtime to be initialized
// (i.e., DAINI must have been called) before any DA value is constructed.
impl<T: DACoefficient> Default for DA<T> {
    fn default() -> Self {
        Self::zero()
    }
}

impl<T: DACoefficient> DA<T> {
    pub fn zero() -> Self {
        let rt = get_runtime().expect("Taylor system not initialized (call OV first)");
        Self {
            coeffs: T::pool_alloc(rt.num_monomials),
            nonzero: Vec::new(),
        }
    }

    pub fn from_coeff(value: T) -> Self {
        let rt = get_runtime().expect("Taylor system not initialized");
        let epsilon = rt.config.epsilon;
        let (mut coeffs, mut nonzero) = T::pool_alloc_da(rt.num_monomials, 1);
        if value.cosy_size() > epsilon {
            coeffs[0] = value;
            nonzero.push(0);
        }
        Self { coeffs, nonzero }
    }

    pub fn variable(var_index: usize) -> Result<Self> {
        let rt = get_runtime()?;
        if var_index == 0 || var_index > rt.config.num_vars {
            anyhow::bail!(
                "Variable index {} out of range [1, {}]",
                var_index,
                rt.config.num_vars
            );
        }
        let flat_idx = rt.variable_indices[var_index - 1];
        let mut coeffs = T::pool_alloc(rt.num_monomials);
        coeffs[flat_idx as usize] = T::one();
        Ok(Self {
            coeffs,
            nonzero: vec![flat_idx],
        })
    }

    #[inline]
    pub fn constant_part(&self) -> T {
        self.coeffs[0]
    }

    pub fn get_coeff(&self, monomial: &Monomial) -> T {
        let rt = get_runtime().expect("Taylor system not initialized");
        if let Some(&idx) = rt.monomial_index.get(monomial) {
            self.coeffs[idx as usize]
        } else {
            T::zero()
        }
    }

    pub fn set_coeff(&mut self, monomial: Monomial, value: T) {
        let rt = get_runtime().expect("Taylor system not initialized");
        let epsilon = rt.config.epsilon;
        let idx = match rt.monomial_index.get(&monomial) {
            Some(&i) => i,
            None => return,
        };
        let was_nz = self.coeffs[idx as usize].abs() > epsilon;
        self.coeffs[idx as usize] = value;
        let is_nz = value.abs() > epsilon;

        if is_nz && !was_nz {
            self.nonzero.push(idx);
        } else if !is_nz && was_nz {
            if let Some(pos) = self.nonzero.iter().position(|&i| i == idx) {
                self.nonzero.swap_remove(pos);
            }
            self.coeffs[idx as usize] = T::zero();
        }
    }

    pub fn trim(&mut self) {
        let rt = get_runtime().expect("Taylor system not initialized");
        let epsilon = rt.config.epsilon;
        self.nonzero.retain(|&i| {
            if self.coeffs[i as usize].abs() > epsilon {
                true
            } else {
                self.coeffs[i as usize] = T::zero();
                false
            }
        });
    }

    #[inline]
    pub fn num_terms(&self) -> usize {
        self.nonzero.len()
    }

    #[inline]
    pub fn is_zero(&self) -> bool {
        self.nonzero.is_empty()
    }

    pub fn from_coeffs(hash_coeffs: FxHashMap<Monomial, T>) -> Self {
        let rt = get_runtime().expect("Taylor system not initialized");
        let epsilon = rt.config.epsilon;
        let mut coeffs = T::pool_alloc(rt.num_monomials);
        let mut nonzero = Vec::new();
        let max_order = rt.config.max_order;
        for (mono, coeff) in hash_coeffs {
            if mono.total_order as u32 > max_order {
                continue;
            }
            if let Some(&idx) = rt.monomial_index.get(&mono) {
                if coeff.abs() > epsilon {
                    coeffs[idx as usize] = coeff;
                    nonzero.push(idx);
                }
            }
        }
        Self { coeffs, nonzero }
    }

    /// A DA holding exactly the given terms (Rosy monomial index,
    /// coefficient), as COSY's READM and READB copy memory cells: no
    /// truncation at the DANOT order and no DAEPS filter. A zero
    /// coefficient stores nothing (a Rosy DA keeps only nonzero terms);
    /// a repeated index adds up.
    pub fn from_cells(cells: impl IntoIterator<Item = (u32, T)>) -> Self {
        // May hold terms above DANOT or below DAEPS: COSY's copy checks
        // every series from now on ([`DA::cosy_clean`]).
        super::config::note_raw_series();
        let n = get_runtime()
            .expect("Taylor system not initialized")
            .num_monomials;
        let mut coeffs = T::pool_alloc(n);
        let mut nonzero = Vec::new();
        for (i, c) in cells {
            coeffs[i as usize] = coeffs[i as usize] + c;
            nonzero.push(i);
        }
        nonzero.sort_unstable();
        nonzero.dedup();
        nonzero.retain(|&i| coeffs[i as usize].abs() != 0.0);
        Self { coeffs, nonzero }
    }

    pub fn coeffs_entries<'a>(
        &'a self,
        rt: &'a TaylorRuntime,
    ) -> impl Iterator<Item = (&'a Monomial, T)> + 'a {
        self.nonzero
            .iter()
            .map(move |&i| (&rt.monomial_list[i as usize], self.coeffs[i as usize]))
    }

    pub fn coeffs_iter(&self) -> Vec<(Monomial, T)> {
        let rt = get_runtime().expect("Taylor system not initialized");
        self.nonzero
            .iter()
            .map(|&i| (rt.monomial_list[i as usize], self.coeffs[i as usize]))
            .collect()
    }

    /// O(1) amortized. Used by Horner's method.
    pub fn add_constant_in_place(&mut self, value: T) {
        let epsilon = get_runtime().map(|rt| rt.config.epsilon).unwrap_or(1e-15);
        // COSY's DAARE / CDACM keep the new constant only when its size is
        // above DAEPS (`.GT.EPS`, unlike the other terms' `.LT.EPS` test):
        // a constant exactly at DAEPS goes. The other terms stay as they are.
        let was_nz = self.coeffs[0].cosy_size() > epsilon;
        self.coeffs[0] = self.coeffs[0] + value;
        let is_nz = self.coeffs[0].cosy_size() > epsilon;

        if is_nz {
            let mut seen_constant = false;
            self.nonzero.retain(|&i| {
                if i == 0 {
                    if seen_constant {
                        false
                    } else {
                        seen_constant = true;
                        true
                    }
                } else {
                    true
                }
            });
            if !seen_constant {
                self.nonzero.push(0);
            }
        } else if was_nz || self.nonzero.contains(&0) {
            self.nonzero.retain(|&i| i != 0);
            self.coeffs[0] = T::zero();
        }
    }

    /// Create the "prime" (non-constant) part of a DA for series evaluation.
    ///
    /// Clones the DA and zeroes its constant part in O(1). Unlike the old
    /// pattern of `da.clone()` + `set_coeff(Monomial::constant(), 0.0)`,
    /// this avoids the RwLock acquisition and HashMap lookup in `set_coeff`.
    pub fn make_prime(&self) -> Self {
        let mut prime = self.clone();
        let epsilon = get_runtime().map(|rt| rt.config.epsilon).unwrap_or(1e-15);
        if prime.coeffs[0].abs() > epsilon {
            prime.coeffs[0] = T::zero();
            // Remove 0 from nonzero list
            if let Some(pos) = prime.nonzero.iter().position(|&i| i == 0) {
                prime.nonzero.swap_remove(pos);
            }
        }
        prime
    }
}

// ============================================================================
// COSY's copy (DACOP / CDCOP)
// ============================================================================

impl<T: DACoefficient> DA<T> {
    /// COSY's copy of a DA or CD: DACOP / CDCOP in mpi_dafox.f. Every
    /// assignment (`Y := X`, `A(I) := X`), every array lookup (`A(I)` read
    /// anywhere) and every expression passed to a procedure goes through
    /// it. It drops the terms above the momentary DANOT order and, for a
    /// DA (not a CD), the coefficients below DAEPS (`IF(ABS(C).LT.EPS)`;
    /// one exactly at DAEPS stays). So a series computed before DANOT was
    /// lowered or DAEPS raised loses those terms when it is copied. The
    /// arithmetic in between does not copy: `(X+0)%1` still sees X's terms
    /// above DANOT (rosy-team/rosy#123, the DACOP finding).
    #[inline(always)]
    pub fn cosy_cut(&mut self) {
        if !self.cosy_clean() {
            self.cosy_cut_slow();
        }
    }

    #[cold]
    #[inline(never)]
    fn cosy_cut_slow(&mut self) {
        let Ok(rt) = get_runtime() else { return };
        let max_order = rt.config.max_order;
        let orders = &rt.monomial_orders[..];
        let eps = rt.config.epsilon;
        let coeffs = &mut self.coeffs;
        self.nonzero.retain(|&i| {
            let iu = i as usize;
            if orders[iu] as u32 <= max_order && (!T::REAL || coeffs[iu].kept(eps)) {
                true
            } else {
                coeffs[iu] = T::zero();
                false
            }
        });
    }

    /// Whether [`DA::cosy_cut`] would leave `self` unchanged. This runs on
    /// every assignment and array read of a series, so it costs one
    /// thread-local read ([`copy_params`]) when no series can be unclean:
    /// a term above DANOT needs DANOT lowered since DAINI, a coefficient
    /// below DAEPS needs DAEPS raised, and otherwise only a series read
    /// from memory or a file can have either ([`super::config::note_raw_series`]).
    /// When one can, the check is one branch-free pass over the
    /// coefficients (the order as an index bound: the monomials are graded).
    #[inline(always)]
    pub fn cosy_clean(&self) -> bool {
        let hot = copy_hot();
        let check_eps = T::REAL && hot & 2 != 0;
        if hot & 1 == 0 && !check_eps {
            return true;
        }
        let n = self.coeffs.len();
        if n as u64 != (hot >> 2) & ((1 << 31) - 1) {
            // Not this runtime's size (or too large to pack): full check.
            return self.cosy_clean_slow();
        }
        let limit = (hot >> 33) as usize;
        if !check_eps && limit <= n {
            // Only the order can be off (the common case after DANOT was
            // lowered): every entry from `limit` on must be zero.
            return self.coeffs[limit..]
                .iter()
                .fold(true, |ok, c| ok & (c.cosy_size() == 0.0));
        }
        self.cosy_clean_slow()
    }

    #[cold]
    #[inline(never)]
    fn cosy_clean_slow(&self) -> bool {
        let Some(p) = copy_params() else {
            return true;
        };
        if self.coeffs.len() != p.num_monomials {
            return true;
        }
        self.cosy_clean_scan(&p, T::REAL && p.check_eps)
    }

    #[inline(never)]
    fn cosy_clean_scan(&self, p: &CopyParams, check_eps: bool) -> bool {
        if p.order_limit == usize::MAX {
            return self.cosy_clean_by_table();
        }
        let n = self.coeffs.len();
        let limit = if p.check_order {
            p.order_limit.min(n)
        } else {
            n
        };
        let k = self.nonzero.len();
        if n <= 64 || n <= 4 * k {
            // Small or dense: one branch-free pass over the coefficients.
            let eps = if check_eps { p.epsilon } else { 0.0 };
            return T::copy_clean_dense(&self.coeffs, limit, eps);
        }
        if check_eps {
            let eps = p.epsilon;
            self.nonzero
                .iter()
                .all(|&i| (i as usize) < limit && self.coeffs[i as usize].kept(eps))
        } else {
            self.nonzero.iter().all(|&i| (i as usize) < limit)
        }
    }

    /// [`DA::cosy_clean`] looking up each term's order (an ungraded list).
    #[cold]
    fn cosy_clean_by_table(&self) -> bool {
        let Ok(rt) = get_runtime() else { return true };
        let max_order = rt.config.max_order;
        let orders = &rt.monomial_orders[..];
        let eps = rt.config.epsilon;
        self.nonzero.iter().all(|&i| {
            let iu = i as usize;
            orders[iu] as u32 <= max_order && (!T::REAL || self.coeffs[iu].kept(eps))
        })
    }

    /// `self` after [`DA::cosy_cut`], by value.
    #[inline]
    pub fn cosy_cut_owned(mut self) -> Self {
        self.cosy_cut();
        self
    }

    /// COSY's copy of `self` ([`DA::cosy_cut`]) as a new value.
    #[inline(never)]
    pub fn cosy_copied(&self) -> Self {
        let Ok(rt) = get_runtime() else {
            return self.clone();
        };
        let n = self.coeffs.len();
        if n != rt.num_monomials {
            return self.clone();
        }
        let max_order = rt.config.max_order;
        let orders = &rt.monomial_orders[..];
        let eps = rt.config.epsilon;
        let (mut coeffs, mut nonzero) = T::pool_alloc_da(n, self.nonzero.len());
        for &i in &self.nonzero {
            let iu = i as usize;
            if orders[iu] as u32 <= max_order && (!T::REAL || self.coeffs[iu].kept(eps)) {
                coeffs[i as usize] = self.coeffs[i as usize];
                nonzero.push(i);
            }
        }
        Self { coeffs, nonzero }
    }
}

// ============================================================================
// Addition: O(K_self + K_rhs), pool-allocated result
// ============================================================================

/// `a + b` (or `a - b` with `SUB`) as COSY's DAADA / DASDA (and CDACD /
/// CDSCD) do it: where both sides have a term, the sum is kept unless it is
/// below DAEPS (one exactly at DAEPS stays); a term only one side has is
/// copied as it is. There is no DANOT cut here: a term above the momentary
/// order (from a series computed before DANOT was lowered) survives until
/// the result is copied ([`DA::cosy_cut`]), so `(X+T-T)%1` still sees it.
/// Terms come out in the order of `a`'s, then `b`'s new ones.
fn cosy_add_sub<T: DACoefficient, const SUB: bool>(a: &DA<T>, b: &DA<T>) -> Result<DA<T>> {
    let rt = get_runtime()?;
    let n = rt.num_monomials;
    let epsilon = rt.config.epsilon;
    let combine = |x: T, y: T| if SUB { x - y } else { x + y };
    let other = |y: T| if SUB { -y } else { y };

    let _scratch = account_result_temp(n);
    // Same term list on both sides (full series meeting full series, as in
    // PHAD's Simo loop): every term is matched, so skip the bitsets.
    if a.nonzero == b.nonzero && a.coeffs.len() == n && b.coeffs.len() == n {
        let (mut coeffs, mut nonzero) = T::pool_alloc_da(n, a.nonzero.len());
        for &i in &a.nonzero {
            let iu = i as usize;
            let c = combine(a.coeffs[iu], b.coeffs[iu]);
            if c.kept(epsilon) {
                coeffs[iu] = c;
                nonzero.push(i);
            }
        }
        return Ok(DA { coeffs, nonzero });
    }
    let words = n.div_ceil(64);
    let mut a_set = bitset_pool_alloc(words);
    let mut both = bitset_pool_alloc(words);

    let (mut coeffs, mut nonzero) = T::pool_alloc_da(n, (a.nonzero.len() + b.nonzero.len()).min(n));
    for &i in &a.nonzero {
        let iu = i as usize;
        coeffs[iu] = a.coeffs[iu];
        a_set[iu / 64] |= 1u64 << (iu % 64);
    }
    for &j in &b.nonzero {
        let ju = j as usize;
        let bit = 1u64 << (ju % 64);
        if a_set[ju / 64] & bit != 0 {
            coeffs[ju] = combine(coeffs[ju], b.coeffs[ju]);
            both[ju / 64] |= bit;
        } else {
            coeffs[ju] = other(b.coeffs[ju]);
        }
    }

    let mut listed = bitset_pool_alloc(words);
    for &i in &a.nonzero {
        let iu = i as usize;
        let bit = 1u64 << (iu % 64);
        if listed[iu / 64] & bit != 0 {
            continue;
        }
        listed[iu / 64] |= bit;
        if both[iu / 64] & bit != 0 && !coeffs[iu].kept(epsilon) {
            coeffs[iu] = T::zero();
        } else {
            nonzero.push(i);
        }
    }
    for &j in &b.nonzero {
        let ju = j as usize;
        let bit = 1u64 << (ju % 64);
        if (a_set[ju / 64] | listed[ju / 64]) & bit == 0 {
            listed[ju / 64] |= bit;
            nonzero.push(j);
        }
    }

    bitset_pool_return(listed);
    bitset_pool_return(a_set);
    bitset_pool_return(both);
    Ok(DA { coeffs, nonzero })
}

impl<T: DACoefficient> Add<&DA<T>> for &DA<T> {
    type Output = Result<DA<T>>;

    #[inline]
    fn add(self, rhs: &DA<T>) -> Self::Output {
        cosy_add_sub::<T, false>(self, rhs)
    }
}

impl<T: DACoefficient> DA<T> {
    /// `self := self + rhs` in place, for `X := X + Y`: COSY's sum
    /// ([`cosy_add_sub`]) followed by the copy into X ([`DA::cosy_cut`]),
    /// with the same result and term order as `&self + rhs` copied; it skips
    /// the new result buffer, the copy of self, and dropping the old value.
    /// PHAD's SIMO loop runs `PHI(I) := PHI(I) + ...` and
    /// `OUTPUT(1) := OUTPUT(1) + ...` per pair.
    pub fn add_assign_exact(&mut self, rhs: &DA<T>) -> Result<()> {
        self.add_assign_cosy(rhs, false)
    }

    /// [`DA::add_assign_exact`] for an array element, `A(I) := A(I) + Y`:
    /// COSY reads `A(I)` through its copy first, so a DA coefficient of
    /// `A(I)` below DAEPS takes no part in the sum.
    pub fn add_assign_element(&mut self, rhs: &DA<T>) -> Result<()> {
        self.add_assign_cosy(rhs, true)
    }

    fn add_assign_cosy(&mut self, rhs: &DA<T>, lookup: bool) -> Result<()> {
        let rt = get_runtime()?;
        let n = rt.num_monomials;
        if self.coeffs.len() != n || rhs.coeffs.len() != n {
            let lhs = if lookup {
                self.cosy_copied()
            } else {
                self.clone()
            };
            *self = (&lhs + rhs)?.cosy_cut_owned();
            return Ok(());
        }
        let epsilon = rt.config.epsilon;
        let max_order = rt.config.max_order;
        let orders = &rt.monomial_orders[..];
        let lookup = lookup && T::REAL;
        // Same term list on both sides: update those terms in place, keeping
        // their order and dropping the ones the copy drops.
        if self.nonzero == rhs.nonzero {
            let coeffs = &mut self.coeffs;
            self.nonzero.retain(|&i| {
                let iu = i as usize;
                if orders[iu] as u32 <= max_order {
                    let s = coeffs[iu];
                    let s = if lookup && !s.kept(epsilon) {
                        T::zero()
                    } else {
                        s
                    };
                    let c = s + rhs.coeffs[iu];
                    if c.kept(epsilon) {
                        coeffs[iu] = c;
                        return true;
                    }
                }
                coeffs[iu] = T::zero();
                false
            });
            return Ok(());
        }
        let words = n.div_ceil(64);

        // Drop self's terms above DANOT (and, for an element, below DAEPS)
        // now; mark the rest.
        let mut self_set = bitset_pool_alloc(words);
        for &i in &self.nonzero {
            let iu = i as usize;
            if orders[iu] as u32 <= max_order && !(lookup && !self.coeffs[iu].kept(epsilon)) {
                self_set[iu / 64] |= 1u64 << (iu % 64);
            } else {
                self.coeffs[iu] = T::zero();
            }
        }
        let mut both = bitset_pool_alloc(words);
        for &j in &rhs.nonzero {
            let ju = j as usize;
            if orders[ju] as u32 <= max_order {
                let bit = 1u64 << (ju % 64);
                if self_set[ju / 64] & bit != 0 {
                    both[ju / 64] |= bit;
                }
                self.coeffs[ju] = self.coeffs[ju] + rhs.coeffs[ju];
            }
        }

        // A matched sum is kept unless below DAEPS (DAADA); an unmatched DA
        // term unless below DAEPS (the copy; a CD's copy keeps it).
        let keep = |c: T, matched: bool| {
            if matched || T::REAL {
                c.kept(epsilon)
            } else {
                c != T::zero()
            }
        };
        let old = std::mem::take(&mut self.nonzero);
        let mut nonzero = nz_alloc((old.len() + rhs.nonzero.len()).min(n));
        let mut listed = bitset_pool_alloc(words);
        for &i in &old {
            let iu = i as usize;
            let bit = 1u64 << (iu % 64);
            if self_set[iu / 64] & bit == 0 {
                continue;
            }
            if listed[iu / 64] & bit == 0 && keep(self.coeffs[iu], both[iu / 64] & bit != 0) {
                nonzero.push(i);
                listed[iu / 64] |= bit;
            } else if listed[iu / 64] & bit == 0 {
                self.coeffs[iu] = T::zero();
            }
        }
        for &j in &rhs.nonzero {
            let ju = j as usize;
            let bit = 1u64 << (ju % 64);
            if self_set[ju / 64] & bit != 0 || orders[ju] as u32 > max_order {
                continue;
            }
            if listed[ju / 64] & bit == 0 {
                if keep(self.coeffs[ju], false) {
                    nonzero.push(j);
                    listed[ju / 64] |= bit;
                } else {
                    self.coeffs[ju] = T::zero();
                }
            }
        }
        nz_return(old);
        bitset_pool_return(self_set);
        bitset_pool_return(both);
        bitset_pool_return(listed);
        self.nonzero = nonzero;
        Ok(())
    }
}

impl<T: DACoefficient> Add<DA<T>> for DA<T> {
    type Output = Result<DA<T>>;
    fn add(self, rhs: DA<T>) -> Self::Output {
        &self + &rhs
    }
}
impl<T: DACoefficient> Add<&DA<T>> for DA<T> {
    type Output = Result<DA<T>>;
    fn add(self, rhs: &DA<T>) -> Self::Output {
        &self + rhs
    }
}
impl<T: DACoefficient> Add<DA<T>> for &DA<T> {
    type Output = Result<DA<T>>;
    fn add(self, rhs: DA<T>) -> Self::Output {
        self + &rhs
    }
}
impl<T: DACoefficient> Add<T> for DA<T> {
    type Output = Result<DA<T>>;
    fn add(self, rhs: T) -> Self::Output {
        &self + rhs
    }
}
impl<T: DACoefficient> Add<T> for &DA<T> {
    type Output = Result<DA<T>>;
    fn add(self, rhs: T) -> Self::Output {
        let mut result = self.clone();
        result.add_constant_in_place(rhs);
        Ok(result)
    }
}

// ============================================================================
// Negation: O(K), pool-allocated result
// ============================================================================

impl<T: DACoefficient> Neg for DA<T> {
    type Output = DA<T>;
    fn neg(self) -> Self::Output {
        -&self
    }
}

impl<T: DACoefficient> Neg for &DA<T> {
    type Output = DA<T>;
    fn neg(self) -> Self::Output {
        let n = self.coeffs.len();
        let _scratch = account_result_temp(n);
        let mut coeffs = T::pool_alloc(n);
        for &i in &self.nonzero {
            coeffs[i as usize] = -self.coeffs[i as usize];
        }
        DA {
            coeffs,
            nonzero: nz_copy(&self.nonzero),
        }
    }
}

// ============================================================================
// Subtraction: O(K_self + K_rhs), pool-allocated result
// ============================================================================

impl<T: DACoefficient> Sub<&DA<T>> for &DA<T> {
    type Output = Result<DA<T>>;

    #[inline]
    fn sub(self, rhs: &DA<T>) -> Self::Output {
        cosy_add_sub::<T, true>(self, rhs)
    }
}

impl<T: DACoefficient> Sub<DA<T>> for DA<T> {
    type Output = Result<DA<T>>;
    fn sub(self, rhs: DA<T>) -> Self::Output {
        &self - &rhs
    }
}
impl<T: DACoefficient> Sub<&DA<T>> for DA<T> {
    type Output = Result<DA<T>>;
    fn sub(self, rhs: &DA<T>) -> Self::Output {
        &self - rhs
    }
}
impl<T: DACoefficient> Sub<DA<T>> for &DA<T> {
    type Output = Result<DA<T>>;
    fn sub(self, rhs: DA<T>) -> Self::Output {
        self - &rhs
    }
}
impl<T: DACoefficient> Sub<T> for DA<T> {
    type Output = Result<DA<T>>;
    fn sub(self, rhs: T) -> Self::Output {
        &self - rhs
    }
}
impl<T: DACoefficient> Sub<T> for &DA<T> {
    type Output = Result<DA<T>>;
    fn sub(self, rhs: T) -> Self::Output {
        self + (-rhs)
    }
}

// ============================================================================
// Multiplication: O(K²) inner loop, pool-allocated result, bitset tracking
// ============================================================================

impl<T: DACoefficient> DA<T> {
    /// Multiply two DAs with a custom truncation order (for progressive Horner).
    ///
    /// Uses inline order checking to skip pairs where `order_a + order_b > trunc_order`.
    /// No auxiliary data structures are allocated — just one comparison per pair.
    /// This enables progressive order truncation in Horner evaluation (issue #18).
    pub fn multiply_truncated(&self, rhs: &DA<T>, trunc_order: u32) -> Result<DA<T>> {
        let rt = get_runtime()?;
        Self::multiply_truncated_with_rt(self, rhs, trunc_order, &rt)
    }

    /// Inner implementation that takes an already-acquired runtime reference.
    /// Avoids redundant RwLock acquisition when called in a loop (e.g. Horner).
    pub(crate) fn multiply_truncated_with_rt(
        lhs: &DA<T>,
        rhs: &DA<T>,
        trunc_order: u32,
        rt: &TaylorRuntime,
    ) -> Result<DA<T>> {
        let n = rt.num_monomials;
        let _scratch = account_result_temp(n);
        let mut result = T::pool_alloc(n);
        let words = (n + 63) / 64;
        let mut written = bitset_pool_alloc(words);
        let mut nonzero = Vec::new();
        multiply_truncated_into(
            &lhs.coeffs,
            &lhs.nonzero,
            &rhs.coeffs,
            &rhs.nonzero,
            trunc_order,
            rt,
            &mut result,
            &mut nonzero,
            &mut written,
        );
        bitset_pool_return(written);
        Ok(DA {
            coeffs: result,
            nonzero,
        })
    }
}

/// Scatter-multiply into `out`. `out` must be length `rt.num_monomials`.
/// Previous contents of `out` at `out_nz` are zeroed; `written` is cleared.
/// Does not check remaining scratch — caller reserved buffers already.
pub(crate) fn multiply_truncated_into<T: DACoefficient>(
    lhs_coeffs: &[T],
    lhs_nz: &[u32],
    rhs_coeffs: &[T],
    rhs_nz: &[u32],
    trunc_order: u32,
    rt: &TaylorRuntime,
    out: &mut [T],
    out_nz: &mut Vec<u32>,
    written: &mut [u64],
) {
    for &i in out_nz.iter() {
        let iu = i as usize;
        if iu < out.len() {
            out[iu] = T::zero();
        }
    }
    out_nz.clear();
    written.fill(0);

    let n = rt.num_monomials;
    let epsilon = rt.config.epsilon;
    let orders = &rt.monomial_orders;
    let trunc_order_u8 = trunc_order as u8;

    if let Some(table) = &rt.mult_table {
        for &i in lhs_nz {
            let ci = lhs_coeffs[i as usize];
            let oi = orders[i as usize];
            if oi > trunc_order_u8 {
                continue;
            }
            let max_b_order = trunc_order_u8 - oi;
            let row = i as usize * n;
            for &j in rhs_nz {
                if orders[j as usize] > max_b_order {
                    continue;
                }
                let k = table[row + j as usize];
                if k != MULT_INVALID {
                    let ku = k as usize;
                    out[ku] = ci.mul_add(rhs_coeffs[j as usize], out[ku]);
                    written[ku / 64] |= 1u64 << (ku % 64);
                }
            }
        }
    } else {
        for &i in lhs_nz {
            let ci = lhs_coeffs[i as usize];
            let oi = orders[i as usize];
            if oi > trunc_order_u8 {
                continue;
            }
            let max_b_order = trunc_order_u8 - oi;
            for &j in rhs_nz {
                if orders[j as usize] > max_b_order {
                    continue;
                }
                let product = rt.monomial_list[i as usize].multiply(&rt.monomial_list[j as usize]);
                if product.within_order(trunc_order) {
                    if let Some(&k) = rt.monomial_index.get(&product) {
                        let ku = k as usize;
                        out[ku] = ci.mul_add(rhs_coeffs[j as usize], out[ku]);
                        written[ku / 64] |= 1u64 << (ku % 64);
                    }
                }
            }
        }
    }

    let words = written.len();
    for word_idx in 0..words {
        let mut word = written[word_idx];
        written[word_idx] = 0;
        while word != 0 {
            let bit = word.trailing_zeros() as usize;
            let idx = word_idx * 64 + bit;
            if idx < n {
                if out[idx].kept(epsilon) {
                    out_nz.push(idx as u32);
                } else {
                    out[idx] = T::zero();
                }
            }
            word &= word - 1;
        }
    }
}

/// DAFSET: drop the product terms whose monomial is not in the filter
/// template (COSY applies the filter to DA and CD multiplications).
fn apply_filter_mask<T: DACoefficient>(coeffs: &mut [T], nonzero: &mut Vec<u32>, mask: &[bool]) {
    nonzero.retain(|&k| {
        if mask[k as usize] {
            true
        } else {
            coeffs[k as usize] = T::zero();
            false
        }
    });
}

impl<T: DACoefficient> Mul<&DA<T>> for &DA<T> {
    type Output = Result<DA<T>>;

    fn mul(self, rhs: &DA<T>) -> Self::Output {
        let rt = get_runtime()?;
        let n = rt.num_monomials;
        let epsilon = rt.config.epsilon;
        let max_order = rt.config.max_order;
        let order_check = max_order < rt.init_order;

        let _scratch = account_result_temp(n);
        let (mut result, mut nonzero) = T::pool_alloc_da(n, n);

        // Dense operands: walk only the valid index triples. An order-6,
        // 3-variable product (PHAD's FMM) is 924 of them, not 84*84 lookups.
        let cut = (max_order as usize).min(rt.dense_prefix.len().saturating_sub(1));
        let dense_len = rt.dense_prefix.get(cut).copied().unwrap_or(0);
        if dense_len > 0
            && !rt.dense_ij.is_empty()
            && self.nonzero.len() * rhs.nonzero.len() > dense_len
        {
            let a = &self.coeffs;
            let b = &rhs.coeffs;
            let ij = &rt.dense_ij;
            let gk = &rt.dense_group_k;
            let ng = rt.dense_group_prefix[cut];
            let groups = &rt.dense_groups[..=ng];
            // One sum per `k`, in the same (i, j) order as before, so the
            // result is bit-identical. Four independent sums at a time keep
            // the FMA units busy instead of waiting on one chain.
            // Every i, j < n and every t < dense_len were built at DAINI, and
            // both operands hold n coefficients. Checked once here, not per term.
            assert!(a.len() >= n && b.len() >= n && ij.len() >= dense_len);
            assert!(groups.last().is_some_and(|&e| e as usize <= dense_len));
            let term = |t: usize, acc: T| {
                // SAFETY: t < dense_len <= ij.len(); i, j < n <= a.len(), b.len().
                unsafe {
                    let p = *ij.get_unchecked(t);
                    a.get_unchecked((p & 0xffff) as usize)
                        .mul_add(*b.get_unchecked((p >> 16) as usize), acc)
                }
            };
            let mut g = 0;
            while g + 4 <= ng {
                let s = [
                    groups[g] as usize,
                    groups[g + 1] as usize,
                    groups[g + 2] as usize,
                    groups[g + 3] as usize,
                ];
                let e = [s[1], s[2], s[3], groups[g + 4] as usize];
                let len = (0..4).map(|u| e[u] - s[u]).min().unwrap_or(0);
                let mut acc = [T::zero(); 4];
                for t in 0..len {
                    acc[0] = term(s[0] + t, acc[0]);
                    acc[1] = term(s[1] + t, acc[1]);
                    acc[2] = term(s[2] + t, acc[2]);
                    acc[3] = term(s[3] + t, acc[3]);
                }
                for u in 0..4 {
                    for t in s[u] + len..e[u] {
                        acc[u] = term(t, acc[u]);
                    }
                    result[gk[g + u] as usize] = acc[u];
                }
                g += 4;
            }
            while g < ng {
                let (s, e) = (groups[g] as usize, groups[g + 1] as usize);
                let mut acc = T::zero();
                for t in s..e {
                    acc = term(t, acc);
                }
                result[gk[g] as usize] = acc;
                g += 1;
            }
            for (idx, c) in result.iter_mut().enumerate() {
                if c.kept(epsilon) {
                    nonzero.push(idx as u32);
                } else {
                    *c = T::zero();
                }
            }
            if let Some(mask) = &rt.filter_mask {
                apply_filter_mask(&mut result, &mut nonzero, mask);
            }
            return Ok(DA {
                coeffs: result,
                nonzero,
            });
        }

        let words = (n + 63) / 64;
        let mut written = bitset_pool_alloc(words);

        if let Some(table) = &rt.mult_table {
            for &i in &self.nonzero {
                let ci = self.coeffs[i as usize];
                let row = i as usize * n;
                for &j in &rhs.nonzero {
                    let k = table[row + j as usize];
                    if k != MULT_INVALID
                        && (!order_check || rt.monomial_orders[k as usize] as u32 <= max_order)
                    {
                        let ku = k as usize;
                        result[ku] = ci.mul_add(rhs.coeffs[j as usize], result[ku]);
                        written[ku / 64] |= 1u64 << (ku % 64);
                    }
                }
            }
        } else {
            for &i in &self.nonzero {
                let ci = self.coeffs[i as usize];
                for &j in &rhs.nonzero {
                    let product =
                        rt.monomial_list[i as usize].multiply(&rt.monomial_list[j as usize]);
                    if product.within_order(max_order) {
                        if let Some(&k) = rt.monomial_index.get(&product) {
                            let ku = k as usize;
                            result[ku] = ci.mul_add(rhs.coeffs[j as usize], result[ku]);
                            written[ku / 64] |= 1u64 << (ku % 64);
                        }
                    }
                }
            }
        }

        for word_idx in 0..words {
            let mut word = written[word_idx];
            while word != 0 {
                let bit = word.trailing_zeros() as usize;
                let idx = word_idx * 64 + bit;
                if idx < n {
                    if result[idx].kept(epsilon) {
                        nonzero.push(idx as u32);
                    } else {
                        result[idx] = T::zero();
                    }
                }
                word &= word - 1;
            }
        }

        bitset_pool_return(written);
        if let Some(mask) = &rt.filter_mask {
            apply_filter_mask(&mut result, &mut nonzero, mask);
        }

        Ok(DA {
            coeffs: result,
            nonzero,
        })
    }
}

impl<T: DACoefficient> Mul<DA<T>> for DA<T> {
    type Output = Result<DA<T>>;
    fn mul(self, rhs: DA<T>) -> Self::Output {
        &self * &rhs
    }
}
impl<T: DACoefficient> Mul<&DA<T>> for DA<T> {
    type Output = Result<DA<T>>;
    fn mul(self, rhs: &DA<T>) -> Self::Output {
        &self * rhs
    }
}
impl<T: DACoefficient> Mul<DA<T>> for &DA<T> {
    type Output = Result<DA<T>>;
    fn mul(self, rhs: DA<T>) -> Self::Output {
        self * &rhs
    }
}

// Scalar multiply: O(K), pool-allocated
impl<T: DACoefficient> Mul<T> for DA<T> {
    type Output = Result<DA<T>>;
    fn mul(self, rhs: T) -> Self::Output {
        &self * rhs
    }
}

impl<T: DACoefficient> Mul<T> for &DA<T> {
    type Output = Result<DA<T>>;
    fn mul(self, rhs: T) -> Self::Output {
        // COSY's DAMRE / CDMCM: each product is kept unless below DAEPS, and
        // nothing is cut by order (a series computed before DANOT was
        // lowered keeps its higher terms until it is copied).
        let rt = get_runtime()?;
        let epsilon = rt.config.epsilon;
        let _scratch = account_result_temp(rt.num_monomials);
        let (mut coeffs, mut nonzero) = T::pool_alloc_da(rt.num_monomials, self.nonzero.len());
        for &i in &self.nonzero {
            let scaled = self.coeffs[i as usize] * rhs;
            if scaled.kept(epsilon) {
                coeffs[i as usize] = scaled;
                nonzero.push(i);
            }
        }
        Ok(DA { coeffs, nonzero })
    }
}

/// A divisor constant at or under `DAEPS` is zero. No runtime means exact zero.
fn da_divisor_vanishes<T: DACoefficient>(g0: T) -> bool {
    let eps = get_runtime().map(|rt| rt.config.epsilon).unwrap_or(0.0);
    !g0.abs().is_finite() || g0.abs() <= eps
}

// ============================================================================
// Division: order-by-order, pool-allocated
// ============================================================================

impl<T: DACoefficient> Div<&DA<T>> for &DA<T> {
    type Output = Result<DA<T>>;

    fn div(self, rhs: &DA<T>) -> Self::Output {
        let g0 = rhs.coeffs[0];
        // PHAD sets `DAEPS 10^(-100)`. A constant the algebra kept, such as
        // 9e-16, is a real divisor. Only a term at or under the cutoff is zero.
        if da_divisor_vanishes(g0) {
            return Err(anyhow::anyhow!("Division by zero"))
                .with_context(|| format!("...while dividing with {rhs:#?}"));
        }
        let rt = get_runtime()?;
        let n = rt.num_monomials;
        let max_order = rt.config.max_order;
        let epsilon = rt.config.epsilon;
        let g0_inv = T::one() / g0;

        let mut g_entries: Vec<(u32, T)> = rhs
            .nonzero
            .iter()
            .filter(|&&i| i != 0)
            .map(|&i| (i, rhs.coeffs[i as usize]))
            .collect();
        g_entries.sort_unstable_by_key(|&(i, _)| i);

        let _scratch = account_result_temp(n);
        let (mut result, mut nonzero) = T::pool_alloc_da(n, n);

        let cut = (max_order as usize).min(rt.dense_group_prefix.len().saturating_sub(1));
        if !rt.dense_ij.is_empty() && cut < rt.dense_group_prefix.len() {
            // `dense_pairs` grouped by output `k` lists every (g, d) with
            // g * d == k, ascending in g: the same terms in the same order as
            // the loops below. A zero divisor term adds exactly 0.
            let ng = rt.dense_group_prefix[cut];
            let groups = &rt.dense_groups[..=ng];
            let ij = &rt.dense_ij;
            let gk = &rt.dense_group_k;
            let rc = &rhs.coeffs;
            assert!(rc.len() >= n && self.coeffs.len() >= n);
            assert!(groups.last().is_some_and(|&e| e as usize <= ij.len()));
            for g in 0..ng {
                let k = gk[g] as usize;
                let mut sum = T::zero();
                for t in groups[g] as usize..groups[g + 1] as usize {
                    // SAFETY: t < ij.len(); packed indices are < n <= rc.len(), result.len().
                    unsafe {
                        let p = *ij.get_unchecked(t);
                        let gi = (p & 0xffff) as usize;
                        if gi == 0 {
                            continue;
                        }
                        sum = rc
                            .get_unchecked(gi)
                            .mul_add(*result.get_unchecked((p >> 16) as usize), sum);
                    }
                }
                let q_m = (self.coeffs[k] - sum) * g0_inv;
                if q_m.kept(epsilon) {
                    result[k] = q_m;
                    nonzero.push(k as u32);
                }
            }
            return Ok(DA {
                coeffs: result,
                nonzero,
            });
        }

        if let Some(quot) = &rt.quot_table {
            // Same terms in the same order as the exponent search below.
            for m_idx in 0..n {
                if rt.monomial_orders[m_idx] as u32 > max_order {
                    break;
                }
                let mut sum = T::zero();
                for &(g_idx, g_coeff) in &g_entries {
                    let d = quot[g_idx as usize * n + m_idx];
                    if d != MULT_INVALID {
                        sum = g_coeff.mul_add(result[d as usize], sum);
                    }
                }
                let q_m = (self.coeffs[m_idx] - sum) * g0_inv;
                if q_m.kept(epsilon) {
                    result[m_idx] = q_m;
                    nonzero.push(m_idx as u32);
                }
            }
            return Ok(DA {
                coeffs: result,
                nonzero,
            });
        }

        for m_idx in 0..n {
            if rt.monomial_orders[m_idx] as u32 > max_order {
                break;
            }
            let f_m = self.coeffs[m_idx];
            let mut sum = T::zero();
            let mono_m = &rt.monomial_list[m_idx];

            for &(g_idx, g_coeff) in &g_entries {
                let mono_g = &rt.monomial_list[g_idx as usize];
                let mut diff = [0u8; MAX_VARS];
                let mut valid = true;
                for v in 0..MAX_VARS {
                    if mono_m.exponents[v] >= mono_g.exponents[v] {
                        diff[v] = mono_m.exponents[v] - mono_g.exponents[v];
                    } else {
                        valid = false;
                        break;
                    }
                }
                if valid {
                    let diff_mono = Monomial::new(diff);
                    if let Some(&diff_idx) = rt.monomial_index.get(&diff_mono) {
                        sum = g_coeff.mul_add(result[diff_idx as usize], sum);
                    }
                }
            }

            let q_m = (f_m - sum) * g0_inv;
            if q_m.kept(epsilon) {
                result[m_idx] = q_m;
                nonzero.push(m_idx as u32);
            }
        }

        Ok(DA {
            coeffs: result,
            nonzero,
        })
    }
}

impl<T: DACoefficient> Div<DA<T>> for DA<T> {
    type Output = Result<DA<T>>;
    fn div(self, rhs: DA<T>) -> Self::Output {
        &self / &rhs
    }
}
impl<T: DACoefficient> Div<DA<T>> for &DA<T> {
    type Output = Result<DA<T>>;
    fn div(self, rhs: DA<T>) -> Self::Output {
        self / &rhs
    }
}
impl<T: DACoefficient> Div<&DA<T>> for DA<T> {
    type Output = Result<DA<T>>;
    fn div(self, rhs: &DA<T>) -> Self::Output {
        &self / rhs
    }
}

// Scalar division: O(K), pool-allocated
impl<T: DACoefficient> Div<T> for DA<T> {
    type Output = Result<DA<T>>;
    fn div(self, rhs: T) -> Self::Output {
        &self / rhs
    }
}
impl<T: DACoefficient> Div<T> for &DA<T> {
    type Output = Result<DA<T>>;
    fn div(self, rhs: T) -> Self::Output {
        // COSY stops only on an exact zero (DADRE: `CKON.EQ.0.D0`; CDDCM:
        // `ABS(CCR)+ABS(CCI).EQ.0.D0`); a divisor at or below DAEPS, or not
        // finite, divides (Intel COSY 10.2, probe fx_conv_div.fox: under
        // DAEPS 1E-10, x/1E-12 is 1E12 x and x/1E-10 is 1E10 x). Rosy took
        // a divisor at or below DAEPS for zero.
        if rhs.cosy_size() == 0.0 {
            if T::REAL {
                anyhow::bail!("$$$ ERROR IN DADRE, DIVISOR IS ZERO");
            }
            anyhow::bail!("$$$ ERROR IN CDDCM, DIVISOR IS ZERO");
        }
        // COSY's DADRE keeps each quotient unless below DAEPS; its CD form
        // (CDDRE, CDDCM: a product with the reciprocal, CDMCM) cuts the same
        // way. No order cut, as for DAMRE.
        let n = self.coeffs.len();
        let _scratch = account_result_temp(n);
        let rt = get_runtime()?;
        let epsilon = rt.config.epsilon;
        let (mut coeffs, mut nonzero) = T::pool_alloc_da(n, self.nonzero.len());
        for &i in &self.nonzero {
            let q = self.coeffs[i as usize] / rhs;
            if q.kept(epsilon) {
                coeffs[i as usize] = q;
                nonzero.push(i);
            }
        }
        Ok(DA { coeffs, nonzero })
    }
}

// ============================================================================
// Display & Debug
// ============================================================================

impl<T: DACoefficient> fmt::Debug for DA<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let rt = get_runtime().map_err(|_| fmt::Error)?;
        write!(f, "DA[")?;
        let mut entries: Vec<_> = self
            .nonzero
            .iter()
            .map(|&i| (i, self.coeffs[i as usize]))
            .collect();
        entries.sort_by_key(|&(i, _)| i);
        for (idx, (i, coeff)) in entries.iter().enumerate() {
            if idx > 0 {
                write!(f, " + ")?;
            }
            write!(f, "{}*{}", coeff, rt.monomial_list[*i as usize])?;
        }
        if entries.is_empty() {
            write!(f, "0")?;
        }
        write!(f, "]")
    }
}

impl<T: DACoefficient> fmt::Display for DA<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.nonzero.is_empty() {
            return write!(f, "0");
        }
        let rt = get_runtime().map_err(|_| fmt::Error)?;
        let mut entries: Vec<_> = self
            .nonzero
            .iter()
            .map(|&i| (i, self.coeffs[i as usize]))
            .collect();
        entries.sort_by_key(|&(i, _)| i);
        for (idx, &(i, coeff)) in entries.iter().enumerate() {
            if idx > 0 {
                write!(f, " + ")?;
            }
            let mono = &rt.monomial_list[i as usize];
            write!(f, "{}", coeff)?;
            if mono.total_order > 0 {
                write!(f, "*{}", mono)?;
            }
        }
        Ok(())
    }
}

// ============================================================================
// Convenience constructors
// ============================================================================

impl DA<f64> {
    pub fn constant(value: f64) -> Self {
        Self::from_coeff(value)
    }
}

impl DA<Complex64> {
    pub fn constant(value: f64) -> Self {
        Self::from_coeff(Complex64::new(value, 0.0))
    }
    pub fn complex_constant(value: Complex64) -> Self {
        Self::from_coeff(value)
    }

    pub fn from_da(da: &DA<f64>) -> Self {
        let n = da.coeffs.len();
        let mut coeffs = Complex64::pool_alloc(n);
        for &i in &da.nonzero {
            coeffs[i as usize] = Complex64::new(da.coeffs[i as usize], 0.0);
        }
        Self {
            coeffs,
            nonzero: nz_copy(&da.nonzero),
        }
    }

    pub fn from_da_parts(real: &DA<f64>, imag: &DA<f64>) -> Self {
        let rt = get_runtime().expect("Taylor system not initialized");
        let n = rt.num_monomials;
        let epsilon = rt.config.epsilon;
        let mut coeffs = Complex64::pool_alloc(n);

        let words = (n + 63) / 64;
        let mut nz_set = vec![0u64; words];

        for &i in &real.nonzero {
            coeffs[i as usize].re = real.coeffs[i as usize];
            nz_set[i as usize / 64] |= 1u64 << (i as usize % 64);
        }
        for &i in &imag.nonzero {
            coeffs[i as usize].im = imag.coeffs[i as usize];
            nz_set[i as usize / 64] |= 1u64 << (i as usize % 64);
        }

        let mut nonzero = Vec::new();
        for word_idx in 0..words {
            let mut word = nz_set[word_idx];
            while word != 0 {
                let bit = word.trailing_zeros() as usize;
                let idx = word_idx * 64 + bit;
                if idx < n && coeffs[idx].abs() > epsilon {
                    nonzero.push(idx as u32);
                }
                word &= word - 1;
            }
        }
        Self { coeffs, nonzero }
    }

    pub fn real_part(&self) -> DA<f64> {
        let rt = get_runtime().expect("Taylor system not initialized");
        let epsilon = rt.config.epsilon;
        let mut coeffs = f64::pool_alloc(rt.num_monomials);
        let mut nonzero = Vec::new();
        for &i in &self.nonzero {
            let re = self.coeffs[i as usize].re;
            if re.abs() > epsilon {
                coeffs[i as usize] = re;
                nonzero.push(i);
            }
        }
        DA { coeffs, nonzero }
    }

    pub fn imag_part(&self) -> DA<f64> {
        let rt = get_runtime().expect("Taylor system not initialized");
        let epsilon = rt.config.epsilon;
        let mut coeffs = f64::pool_alloc(rt.num_monomials);
        let mut nonzero = Vec::new();
        for &i in &self.nonzero {
            let im = self.coeffs[i as usize].im;
            if im.abs() > epsilon {
                coeffs[i as usize] = im;
                nonzero.push(i);
            }
        }
        DA { coeffs, nonzero }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serial_test::serial;

    use crate::taylor::config::{cleanup_taylor, get_runtime, init_taylor, set_epsilon};

    /// COSY drops a coefficient only when its size is below DAEPS
    /// (`IF(ABS(C).LT.EPS)`): one exactly at DAEPS stays, a NaN stays, an
    /// exact zero is never stored. A CD coefficient's size is |re| + |im|.
    #[test]
    fn kept_is_cosy_lt_test() {
        let eps = 2f64.powi(-30);
        let below = f64::from_bits(eps.to_bits() - 1);
        let above = f64::from_bits(eps.to_bits() + 1);
        assert!(eps.kept(eps) && (-eps).kept(eps) && above.kept(eps));
        assert!(!below.kept(eps) && !(-below).kept(eps));
        assert!(f64::NAN.kept(eps));
        assert!(!0.0f64.kept(eps) && !0.0f64.kept(0.0));
        assert!(1e-300f64.kept(0.0));
        let half = Complex64::new(eps / 2.0, -eps / 2.0);
        assert!(
            half.kept(eps),
            "|re|+|im| = eps, though the modulus is below"
        );
        let less = Complex64::new(below / 2.0, below / 2.0);
        assert!(!less.kept(eps));
        assert!(!Complex64::new(0.0, 0.0).kept(0.0));
    }

    fn series_1_to_3() -> DA<f64> {
        // 1 + x + x^2 + x^3
        let x = DA::<f64>::variable(1).unwrap();
        let x2 = (&x * &x).unwrap();
        let x3 = (&x2 * &x).unwrap();
        let s = (&(&x + &x2).unwrap() + &x3).unwrap();
        (&s + 1.0).unwrap()
    }

    /// COSY's copy (DACOP) drops the terms above DANOT. Rosy checks a
    /// series only once DANOT is below the highest order used since DAINI
    /// (or DAEPS above the lowest value, or a series was read raw).
    #[test]
    #[serial]
    fn copy_cuts_after_danot_is_lowered_and_not_before() {
        use crate::taylor::config::{copy_params, note_raw_series, set_truncation_order};
        cleanup_taylor();
        init_taylor(3, 1).unwrap();
        set_epsilon(1e-20).unwrap();
        let s = series_1_to_3();
        let p = copy_params().unwrap();
        assert!(!p.check_order && !p.check_eps);
        assert!(s.cosy_clean());
        set_truncation_order(2).unwrap();
        assert!(copy_params().unwrap().check_order);
        assert!(!s.cosy_clean());
        let cut = s.cosy_copied();
        assert_eq!(cut.num_terms(), 3, "x^3 is above DANOT 2, x^2 at it stays");
        assert!(cut.cosy_clean());
        let mut owned = s.clone();
        owned.cosy_cut();
        assert_eq!(owned, cut);
        set_truncation_order(1).unwrap();
        assert_eq!(s.cosy_copied().num_terms(), 2);
        set_truncation_order(0).unwrap();
        assert_eq!(s.cosy_copied().num_terms(), 1);
        // Back at the highest order: nothing can be above it.
        set_truncation_order(3).unwrap();
        assert!(!copy_params().unwrap().check_order);
        assert!(s.cosy_clean());
        assert_eq!(s.cosy_copied().num_terms(), 4);
        // A series read from stored cells may hold anything until DAINI.
        note_raw_series();
        let p = copy_params().unwrap();
        assert!(p.check_order && p.check_eps);
        cleanup_taylor();
        init_taylor(3, 1).unwrap();
        let p = copy_params().unwrap();
        assert!(!p.check_order && !p.check_eps);
        cleanup_taylor();
        assert!(copy_params().is_none());
    }

    /// DACOP drops a DA coefficient below DAEPS (exactly DAEPS stays); CDCOP
    /// keeps every CD coefficient. Checked only once DAEPS was raised.
    #[test]
    #[serial]
    fn copy_cuts_below_daeps_for_da_only() {
        use crate::taylor::config::copy_params;
        cleanup_taylor();
        init_taylor(2, 1).unwrap();
        let eps = 2f64.powi(-30);
        set_epsilon(1e-30).unwrap();
        let x = DA::<f64>::variable(1).unwrap();
        let below = f64::from_bits(eps.to_bits() - 1);
        let s = (&(&(&x * &x).unwrap() * below).unwrap() + &(&x * eps).unwrap()).unwrap();
        let s = (&s + eps).unwrap();
        assert_eq!(s.num_terms(), 3);
        let c = DA::<Complex64>::from_da(&s);
        set_epsilon(eps).unwrap();
        assert!(copy_params().unwrap().check_eps);
        let cut = s.cosy_copied();
        assert_eq!(cut.num_terms(), 2, "eps and eps*x stay, below*x^2 goes");
        assert!(c.cosy_clean(), "a CD's copy keeps small coefficients");
        assert_eq!(c.cosy_copied().num_terms(), 3);
        // Lowered again to (or below) the lowest value: nothing to check.
        set_epsilon(1e-30).unwrap();
        assert!(!copy_params().unwrap().check_eps);
        assert!(s.cosy_clean());
        cleanup_taylor();
    }

    /// `A(I) := A(I) + Y` reads A(I) through COSY's copy, `X := X + Y` does
    /// not: a coefficient of the left side below DAEPS joins the sum only
    /// for a variable.
    #[test]
    #[serial]
    fn add_assign_element_drops_left_coefficients_below_daeps() {
        cleanup_taylor();
        init_taylor(2, 1).unwrap();
        let eps = 2f64.powi(-30);
        set_epsilon(1e-30).unwrap();
        let x = DA::<f64>::variable(1).unwrap();
        let half = (&x * (eps / 2.0)).unwrap();
        let left = (&(&x * &x).unwrap() + &half).unwrap();
        set_epsilon(eps).unwrap();
        let mut var = left.clone();
        var.add_assign_exact(&half).unwrap();
        assert_eq!(var.num_terms(), 2, "eps/2 + eps/2 = eps is kept");
        let mut elem = left.clone();
        elem.add_assign_element(&half).unwrap();
        assert_eq!(
            elem.num_terms(),
            1,
            "only x^2: the element's eps/2 x is cut first"
        );
        cleanup_taylor();
    }

    #[test]
    #[serial]
    fn scalar_multiply_prunes_coefficients_below_runtime_epsilon() {
        cleanup_taylor();
        init_taylor(2, 2).unwrap();
        set_epsilon(1e-16).unwrap();

        let x = DA::<f64>::variable(1).unwrap();
        let scaled = (&x * 8.0e-17).unwrap();

        assert!(scaled.is_zero());

        cleanup_taylor();
    }

    #[test]
    #[serial]
    fn scalar_multiply_keeps_coefficients_above_runtime_epsilon() {
        cleanup_taylor();
        init_taylor(2, 2).unwrap();
        set_epsilon(1e-16).unwrap();

        let x = DA::<f64>::variable(1).unwrap();
        let scaled = (&x * 2.0e-16).unwrap();

        assert_eq!(scaled.num_terms(), 1);

        cleanup_taylor();
    }

    #[test]
    #[serial]
    fn division_allows_a_constant_above_daeps() {
        cleanup_taylor();
        init_taylor(4, 1).unwrap();
        // PHAD uses `DAEPS 10^(-100)`. 9e-16 is a kept coefficient, not zero.
        set_epsilon(1e-100).unwrap();
        let tiny = DA::<f64>::from_coeff(9.44e-16);
        let quot = (&DA::<f64>::from_coeff(1.0) / &tiny).unwrap();
        let c0 = quot.coeffs[0];
        assert!((c0 - 1.0 / 9.44e-16).abs() / c0.abs() < 1e-12);
        cleanup_taylor();
    }

    #[test]
    #[serial]
    fn division_rejects_a_constant_at_or_under_daeps() {
        cleanup_taylor();
        init_taylor(2, 1).unwrap();
        set_epsilon(1e-15).unwrap();
        let tiny = DA::<f64>::from_coeff(9.44e-16);
        assert!((&DA::<f64>::from_coeff(1.0) / &tiny).is_err());
        assert!((&DA::<f64>::from_coeff(1.0) / &DA::<f64>::from_coeff(0.0)).is_err());
        cleanup_taylor();
    }

    #[test]
    #[serial]
    fn da_add_works_when_scrlen_too_small() {
        cleanup_taylor();
        let mut c = crate::DEFAULT_SCRLEN as f64;
        crate::rosy_scrlen(&mut c).unwrap();

        init_taylor(1, 1).unwrap();
        // n = 2 monomials; 1 word cannot hold a result temp — must heap-fallback.
        let mut tiny = 1.0;
        crate::rosy_scrlen(&mut tiny).unwrap();

        let x = DA::<f64>::variable(1).unwrap();
        let sum = (&x + &x).expect("DA add should heap-fallback when SCRLEN is too small");
        assert!(
            (sum.coeffs[get_runtime().unwrap().variable_indices[0] as usize] - 2.0).abs() < 1e-14
        );

        let mut q = -1.0;
        crate::rosy_scrlen(&mut q).unwrap();
        assert_eq!(q, 1.0);

        let mut restore = crate::DEFAULT_SCRLEN as f64;
        crate::rosy_scrlen(&mut restore).unwrap();
        cleanup_taylor();
    }

    #[test]
    #[serial]
    fn horner_scratch_ping_pong_matches_heap_horner() {
        cleanup_taylor();
        init_taylor(5, 2).unwrap();
        let x = DA::<f64>::variable(1).unwrap();
        let prime = x.make_prime();
        // exp series truncated: 1 + x + x^2/2 + x^3/6 + x^4/24 + x^5/120
        let xf = [1.0, 1.0, 0.5, 1.0 / 6.0, 1.0 / 24.0, 1.0 / 120.0];
        let ping = {
            let rt = get_runtime().unwrap();
            DA::<f64>::horner_eval_with_rt(&prime, &xf, &rt).unwrap()
        };

        // Heap path: successive truncated muls (same algebra as the old Horner).
        // Drop RuntimeRef before add_constant_in_place — std RwLock is not reentrant.
        let mut heap = DA::<f64>::from_coeff(xf[xf.len() - 1]);
        for i in (0..xf.len() - 1).rev() {
            let steps_from_end = (xf.len() - 1) - i;
            {
                let rt = get_runtime().unwrap();
                let trunc_order = (steps_from_end as u32).min(rt.config.max_order);
                heap = DA::multiply_truncated_with_rt(&heap, &prime, trunc_order, &rt).unwrap();
            }
            heap.add_constant_in_place(xf[i]);
        }
        assert_eq!(ping, heap);

        cleanup_taylor();
    }
}
