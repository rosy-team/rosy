#![cfg_attr(feature = "nightly-simd", feature(portable_simd))]

//! # Rosy Runtime Library
//!
//! The embedded runtime library that ships with every generated Rust project.
//! Contains operator implementations, intrinsic functions, type definitions,
//! MPI support, Taylor series (DA/CD), and the optimizer.
//!
//! ## Type Aliases
//!
//! | Rosy Type | Rust Type | Description |
//! |-----------|-----------|-------------|
//! | `RE` | `f64` | Real number |
//! | `ST` | `String` | String |
//! | `LO` | `bool` | Logical (boolean) |
//! | `CM` | `Complex64` | Complex number |
//! | `VE` | `Vec<f64>` | Vector of reals |
//! | `DA` | [`taylor::DA`] | Differential Algebra (Taylor series) |
//! | `CD` | [`taylor::CD`] | Complex Differential Algebra |
//!
//! ## Sub-modules
//!
//! | Module | Contents |
//! |--------|----------|
//! | [`operators`] | Binary operator dispatch (add, sub, mult, div, etc.) |
//! | [`intrinsics`] | Built-in math functions (sin, sqr, exp, etc.) |
//! | [`core`] | Core I/O, file management, concatenation |
//! | [`taylor`] | DA/CD Taylor series implementation |
//! | `mpi` | MPI parallel context |
//! | [`optimizer`] | FIT loop optimization algorithms |

pub mod core;
pub mod fmmtree;
pub mod intrinsics;
#[cfg(feature = "mpi")]
pub mod mpi;
#[cfg(not(feature = "mpi"))]
mod mpi_serial;
pub mod operators;
pub mod optimizer;
pub mod output;
#[cfg(feature = "mpi")]
pub mod pstore;
pub mod registry;
pub mod strict;
pub mod taylor;
pub mod value;

/// Crates the code that `rosy!` (crate `rosy-macros`) generates refers to,
/// so a crate using the macro needs only `rosy-lib` as a dependency.
#[doc(hidden)]
pub mod __macro_support {
    pub use anyhow;
    pub use num_complex;
}

pub use core::*;
pub use intrinsics::*;
#[cfg(feature = "mpi")]
pub use mpi::*;
#[cfg(not(feature = "mpi"))]
pub use mpi_serial::*;
pub use operators::*;
#[cfg(feature = "mpi")]
pub use pstore::{ExternFn, PsCell, RustExternFn, extern_call, extern_call_rust};
pub use registry::{
    BinaryOp, INTRINSICS, Intrinsic, IntrinsicTyping, UnaryOp, binary_return_type,
    lookup_intrinsic, unary_return_type,
};
pub use value::{RosyValue, rosy_append_ve, rosy_dyn_binary};

pub use taylor::{CD, DA, DEFAULT_SCRLEN, rosy_scrlen};

pub trait ExpectReExt {
    fn expect_re(&self) -> anyhow::Result<f64>;
}
impl ExpectReExt for f64 {
    fn expect_re(&self) -> anyhow::Result<f64> {
        Ok(*self)
    }
}

pub trait LenExt {
    fn len(&self) -> usize;
}
impl LenExt for f64 {
    fn len(&self) -> usize {
        1
    }
}

/// Anything the generated code might use as a real / index / cast source.
pub trait IntoF64 {
    fn into_f64(self) -> f64;
}
impl IntoF64 for f64 {
    fn into_f64(self) -> f64 {
        self
    }
}
impl IntoF64 for usize {
    fn into_f64(self) -> f64 {
        self as f64
    }
}
impl IntoF64 for u64 {
    fn into_f64(self) -> f64 {
        self as f64
    }
}
impl IntoF64 for u32 {
    fn into_f64(self) -> f64 {
        self as f64
    }
}
impl IntoF64 for &f64 {
    fn into_f64(self) -> f64 {
        *self
    }
}
impl IntoF64 for RosyValue {
    fn into_f64(self) -> f64 {
        self.as_f64()
    }
}
impl IntoF64 for &RosyValue {
    fn into_f64(self) -> f64 {
        self.as_f64()
    }
}
impl IntoF64 for &mut RosyValue {
    fn into_f64(self) -> f64 {
        self.as_f64()
    }
}

pub trait AsF64 {
    fn as_f64_val(&self) -> f64;
}
impl AsF64 for f64 {
    fn as_f64_val(&self) -> f64 {
        *self
    }
}
impl AsF64 for usize {
    fn as_f64_val(&self) -> f64 {
        *self as f64
    }
}
impl AsF64 for u64 {
    fn as_f64_val(&self) -> f64 {
        *self as f64
    }
}
impl AsF64 for String {
    fn as_f64_val(&self) -> f64 {
        self.trim().parse().unwrap_or_else(|_| {
            crate::strict::lossy(|| format!("string {self:?} read as the number 0"));
            0.0
        })
    }
}
impl AsF64 for RosyValue {
    fn as_f64_val(&self) -> f64 {
        self.as_f64()
    }
}
impl AsF64 for DA {
    fn as_f64_val(&self) -> f64 {
        self.constant_part()
    }
}
impl<T: AsF64 + ?Sized> AsF64 for &T {
    fn as_f64_val(&self) -> f64 {
        (**self).as_f64_val()
    }
}

/// `x.round() as usize`, without the libm call. Baseline x86-64 has no
/// rounding instruction, so `f64::round` is a function call, and every
/// array index and list extract in generated code took one (about 2% of a
/// PHAD rank). For 0 <= x < 2^52 the truncation and fraction are exact, so
/// this is identical; anything else takes `round()` itself.
#[inline(always)]
pub fn rosy_round_index(x: f64) -> usize {
    if (0.0..4.5e15).contains(&x) {
        let t = x as u64;
        (if x - t as f64 >= 0.5 { t + 1 } else { t }) as usize
    } else {
        x.round() as usize
    }
}

#[inline]
pub fn rosy_as_usize(v: &impl AsF64) -> usize {
    v.as_f64_val() as usize
}
#[inline]
pub fn rosy_as_u32(v: &impl AsF64) -> u32 {
    v.as_f64_val() as u32
}
#[inline]
pub fn rosy_as_u64(v: &impl AsF64) -> u64 {
    v.as_f64_val() as u64
}
#[inline]
pub fn rosy_as_i64(v: &impl AsF64) -> i64 {
    v.as_f64_val() as i64
}
#[inline]
pub fn rosy_as_f64(v: &impl AsF64) -> f64 {
    v.as_f64_val()
}

/// Write a real into either `f64` or an `ANY` cell.
pub trait SetF64 {
    fn set_f64(&mut self, v: f64);
}
impl SetF64 for f64 {
    fn set_f64(&mut self, v: f64) {
        *self = v;
    }
}
impl SetF64 for RosyValue {
    fn set_f64(&mut self, v: f64) {
        *self = RosyValue::RE(v);
    }
}

pub trait RecstFmt {
    fn recst_fmt(&self) -> String;
}
impl RecstFmt for str {
    fn recst_fmt(&self) -> String {
        self.to_string()
    }
}
impl RecstFmt for String {
    fn recst_fmt(&self) -> String {
        self.clone()
    }
}
impl RecstFmt for &String {
    fn recst_fmt(&self) -> String {
        (*self).clone()
    }
}
impl RecstFmt for &str {
    fn recst_fmt(&self) -> String {
        (*self).to_string()
    }
}
impl RecstFmt for RosyValue {
    fn recst_fmt(&self) -> String {
        match self {
            RosyValue::ST(s) => s.clone(),
            other => other.rosy_display(),
        }
    }
}
impl RecstFmt for &RosyValue {
    fn recst_fmt(&self) -> String {
        (*self).recst_fmt()
    }
}

pub trait PolvalDaSrc {
    fn to_da_vec(&self) -> Vec<DA>;
}
impl PolvalDaSrc for Vec<f64> {
    fn to_da_vec(&self) -> Vec<DA> {
        Vec::new()
    }
}
impl PolvalDaSrc for Vec<DA> {
    fn to_da_vec(&self) -> Vec<DA> {
        self.clone()
    }
}
impl PolvalDaSrc for [DA] {
    fn to_da_vec(&self) -> Vec<DA> {
        self.to_vec()
    }
}
impl PolvalDaSrc for Vec<RosyValue> {
    fn to_da_vec(&self) -> Vec<DA> {
        self.iter()
            .map(|v| v.clone().expect_da().unwrap_or_else(|_| DA::zero()))
            .collect()
    }
}
impl PolvalDaSrc for [RosyValue] {
    fn to_da_vec(&self) -> Vec<DA> {
        self.iter()
            .map(|v| v.clone().expect_da().unwrap_or_else(|_| DA::zero()))
            .collect()
    }
}
impl PolvalDaSrc for RosyValue {
    fn to_da_vec(&self) -> Vec<DA> {
        match self {
            RosyValue::DA(d) => vec![d.clone()],
            RosyValue::Arr(v) => v
                .iter()
                .map(|x| x.clone().expect_da().unwrap_or_else(|_| DA::zero()))
                .collect(),
            _ => Vec::new(),
        }
    }
}

pub trait PolvalReSrc {
    fn to_re_vec(&self) -> Vec<f64>;
}
impl PolvalReSrc for Vec<f64> {
    fn to_re_vec(&self) -> Vec<f64> {
        self.clone()
    }
}
impl PolvalReSrc for f64 {
    fn to_re_vec(&self) -> Vec<f64> {
        vec![*self]
    }
}
impl PolvalReSrc for [f64] {
    fn to_re_vec(&self) -> Vec<f64> {
        self.to_vec()
    }
}
impl PolvalReSrc for Vec<RosyValue> {
    fn to_re_vec(&self) -> Vec<f64> {
        self.iter().map(|v| v.as_f64()).collect()
    }
}
impl PolvalReSrc for [RosyValue] {
    fn to_re_vec(&self) -> Vec<f64> {
        self.iter().map(|v| v.as_f64()).collect()
    }
}
impl PolvalReSrc for RosyValue {
    fn to_re_vec(&self) -> Vec<f64> {
        match self {
            RosyValue::VE(v) => v.clone(),
            RosyValue::Arr(v) => v.iter().map(|x| x.as_f64()).collect(),
            other => vec![other.as_f64()],
        }
    }
}

pub trait PolvalReDst {
    fn load_re_vec(&self) -> Vec<f64>;
    fn store_re_vec(&mut self, v: Vec<f64>);
}
impl PolvalReDst for Vec<f64> {
    fn load_re_vec(&self) -> Vec<f64> {
        self.clone()
    }
    fn store_re_vec(&mut self, v: Vec<f64>) {
        *self = v;
    }
}
impl PolvalReDst for Vec<RosyValue> {
    fn load_re_vec(&self) -> Vec<f64> {
        self.iter().map(|x| x.as_f64()).collect()
    }
    fn store_re_vec(&mut self, v: Vec<f64>) {
        if v.len() > self.len() {
            self.resize(v.len(), RosyValue::RE(0.0));
        }
        for (i, x) in v.into_iter().enumerate() {
            self[i] = RosyValue::RE(x);
        }
    }
}
impl PolvalReDst for &mut Vec<RosyValue> {
    fn load_re_vec(&self) -> Vec<f64> {
        self.iter().map(|x| x.as_f64()).collect()
    }
    fn store_re_vec(&mut self, v: Vec<f64>) {
        **self = v.into_iter().map(RosyValue::RE).collect();
    }
}
impl PolvalReDst for RosyValue {
    fn load_re_vec(&self) -> Vec<f64> {
        self.to_re_vec()
    }
    fn store_re_vec(&mut self, v: Vec<f64>) {
        *self = RosyValue::Arr(v.into_iter().map(RosyValue::RE).collect());
    }
}

pub trait AsDaDst {
    fn load_da_vec(&self) -> Vec<DA>;
    fn store_da_vec(&mut self, v: Vec<DA>);
    /// Store results where `None` is COSY's real 0 (DADIU/DADMU when the
    /// division is not possible). A cell that can hold any type becomes the
    /// real 0; a DA-typed one gets the zero DA.
    fn store_da_results(&mut self, v: Vec<Option<DA>>) {
        self.store_da_vec(v.into_iter().map(|d| d.unwrap_or_else(DA::zero)).collect());
    }
}
impl AsDaDst for Vec<DA> {
    fn load_da_vec(&self) -> Vec<DA> {
        self.clone()
    }
    fn store_da_vec(&mut self, v: Vec<DA>) {
        *self = v;
    }
}
impl AsDaDst for Vec<RosyValue> {
    fn load_da_vec(&self) -> Vec<DA> {
        self.as_da_vec()
    }
    fn store_da_vec(&mut self, v: Vec<DA>) {
        if v.len() > self.len() {
            self.resize(v.len(), RosyValue::RE(0.0));
        }
        for (i, x) in v.into_iter().enumerate() {
            self[i] = RosyValue::DA(x);
        }
    }
    fn store_da_results(&mut self, v: Vec<Option<DA>>) {
        if v.len() > self.len() {
            self.resize(v.len(), RosyValue::RE(0.0));
        }
        for (i, x) in v.into_iter().enumerate() {
            self[i] = x.map_or(RosyValue::RE(0.0), RosyValue::DA);
        }
    }
}
/// Store a DA procedure's result into its output argument.
pub fn rosy_store_da(dst: &mut impl AsDaDst, v: Vec<DA>) {
    dst.store_da_vec(v);
}

/// A single DA variable (`VARIABLE (DA) G`) as an output: it takes the
/// first component.
impl AsDaDst for DA {
    fn load_da_vec(&self) -> Vec<DA> {
        vec![self.clone()]
    }
    fn store_da_vec(&mut self, v: Vec<DA>) {
        *self = v.into_iter().next().unwrap_or_else(DA::zero);
    }
}
impl AsDaDst for f64 {
    fn load_da_vec(&self) -> Vec<DA> {
        Vec::new()
    }
    fn store_da_vec(&mut self, _v: Vec<DA>) {}
}
impl AsDaDst for RosyValue {
    fn load_da_vec(&self) -> Vec<DA> {
        self.as_da_vec()
    }
    fn store_da_vec(&mut self, v: Vec<DA>) {
        if v.len() == 1 {
            *self = RosyValue::DA(v.into_iter().next().unwrap());
        } else {
            *self = RosyValue::Arr(v.into_iter().map(RosyValue::DA).collect());
        }
    }
    fn store_da_results(&mut self, v: Vec<Option<DA>>) {
        let cell = |x: Option<DA>| x.map_or(RosyValue::RE(0.0), RosyValue::DA);
        if v.len() == 1 {
            *self = cell(v.into_iter().next().unwrap());
        } else {
            *self = RosyValue::Arr(v.into_iter().map(cell).collect());
        }
    }
}

/// COSY's `DA(x)` of a value that is not a variable number (manual A.3):
/// DA of a DA has no effect and DA of a CD takes its real part. A real
/// gives the x-th identity component.
pub fn rosy_da_of(x: &RosyValue) -> anyhow::Result<DA> {
    match x {
        RosyValue::DA(d) => Ok(d.clone()),
        RosyValue::CD(c) => Ok(c.real_part()),
        other => DA::variable(rosy_as_usize(&other.as_f64())),
    }
}
/// COSY's `CD(x)`: CD of a DA converts it, CD of a CD has no effect, a real
/// gives the x-th identity component (manual A.3).
pub fn rosy_cd_of(x: &RosyValue) -> anyhow::Result<CD> {
    match x {
        RosyValue::DA(d) => Ok(CD::from_da(d)),
        RosyValue::CD(c) => Ok(c.clone()),
        other => CD::variable(rosy_as_usize(&other.as_f64())),
    }
}

pub trait AsDaRef {
    fn as_da_vec(&self) -> Vec<DA>;
}
/// Copy a DA procedure's input out before the call, so the same variable
/// can also be the output (COSY's `DAFILT G G`) without a borrow conflict.
pub fn rosy_da_input(x: &impl AsDaRef) -> Vec<DA> {
    x.as_da_vec()
}
impl AsDaRef for Vec<DA> {
    fn as_da_vec(&self) -> Vec<DA> {
        self.clone()
    }
}
impl AsDaRef for DA {
    fn as_da_vec(&self) -> Vec<DA> {
        vec![self.clone()]
    }
}
impl AsDaRef for f64 {
    fn as_da_vec(&self) -> Vec<DA> {
        vec![DA::constant(*self)]
    }
}
impl AsDaRef for RosyValue {
    fn as_da_vec(&self) -> Vec<DA> {
        match self {
            RosyValue::DA(d) => vec![d.clone()],
            RosyValue::Arr(v) => v
                .iter()
                .map(|x| x.clone().expect_da().unwrap_or_else(|_| DA::zero()))
                .collect(),
            other => vec![DA::constant(other.as_f64())],
        }
    }
}
impl AsDaRef for Vec<RosyValue> {
    fn as_da_vec(&self) -> Vec<DA> {
        self.iter()
            .map(|v| v.clone().expect_da().unwrap_or_else(|_| DA::zero()))
            .collect()
    }
}
impl AsDaRef for [RosyValue] {
    fn as_da_vec(&self) -> Vec<DA> {
        self.iter()
            .map(|v| v.clone().expect_da().unwrap_or_else(|_| DA::zero()))
            .collect()
    }
}

pub trait AsCdRef {
    fn as_cd_vec(&self) -> Vec<CD>;
}
impl AsCdRef for DA {
    fn as_cd_vec(&self) -> Vec<CD> {
        vec![CD::from_da(self)]
    }
}
impl AsCdRef for CD {
    fn as_cd_vec(&self) -> Vec<CD> {
        vec![self.clone()]
    }
}
impl AsCdRef for Vec<CD> {
    fn as_cd_vec(&self) -> Vec<CD> {
        self.clone()
    }
}
impl AsCdRef for [CD] {
    fn as_cd_vec(&self) -> Vec<CD> {
        self.to_vec()
    }
}
impl AsCdRef for RosyValue {
    fn as_cd_vec(&self) -> Vec<CD> {
        match self {
            RosyValue::CD(d) => vec![d.clone()],
            RosyValue::DA(d) => vec![CD::from_da(d)],
            RosyValue::Arr(v) => v.iter().map(|x| x.as_cd()).collect(),
            other => vec![other.as_cd()],
        }
    }
}
impl AsCdRef for Vec<RosyValue> {
    fn as_cd_vec(&self) -> Vec<CD> {
        self.iter().map(|x| x.as_cd()).collect()
    }
}
pub trait AsCdDst {
    fn load_cd_vec(&self) -> Vec<CD>;
    fn store_cd_vec(&mut self, v: Vec<CD>);
}
impl AsCdDst for Vec<CD> {
    fn load_cd_vec(&self) -> Vec<CD> {
        self.clone()
    }
    fn store_cd_vec(&mut self, v: Vec<CD>) {
        *self = v;
    }
}
impl AsCdDst for CD {
    fn load_cd_vec(&self) -> Vec<CD> {
        vec![self.clone()]
    }
    fn store_cd_vec(&mut self, v: Vec<CD>) {
        *self = v.into_iter().next().unwrap_or_else(CD::zero);
    }
}
impl AsCdDst for f64 {
    fn load_cd_vec(&self) -> Vec<CD> {
        Vec::new()
    }
    fn store_cd_vec(&mut self, _v: Vec<CD>) {}
}
impl AsCdDst for Vec<f64> {
    fn load_cd_vec(&self) -> Vec<CD> {
        Vec::new()
    }
    fn store_cd_vec(&mut self, _v: Vec<CD>) {}
}

pub fn rosy_velget(v: &impl PolvalReSrc, idx: impl IntoF64) -> anyhow::Result<f64> {
    let src = v.to_re_vec();
    let i = rosy_as_usize(&idx.into_f64());
    if i < 1 || i > src.len() {
        return Ok(0.0);
    }
    Ok(src[i - 1])
}

fn vezero_components(xs: &mut [f64], thresh: f64) {
    for x in xs {
        if x.abs() > thresh {
            *x = 0.0;
        }
    }
}

fn vezero_cell(v: &mut RosyValue, thresh: f64) {
    match v {
        RosyValue::VE(xs) => vezero_components(xs, thresh),
        RosyValue::RE(x) => {
            if x.abs() > thresh {
                *x = 0.0;
            }
        }
        RosyValue::Arr(cells) => {
            for cell in cells {
                vezero_cell(cell, thresh);
            }
        }
        other => {
            if other.as_f64().abs() > thresh {
                *other = RosyValue::RE(0.0);
            }
        }
    }
}

/// Zero components whose absolute value exceeds `thresh`.
///
/// `n` is how many items to inspect:
/// - a `VE` / `Vec<f64>`: the first `n` components
/// - an array of cells (`PART`, etc.): the first `n` cells, and every
///   component of each cell (so a lost particle is zeroed on that axis,
///   not collapsed to the reference ray)
pub trait VezeroDst {
    fn vezero(&mut self, n: usize, thresh: f64);
}

impl VezeroDst for Vec<f64> {
    fn vezero(&mut self, n: usize, thresh: f64) {
        let end = n.min(self.len());
        vezero_components(&mut self[..end], thresh);
    }
}

impl VezeroDst for Vec<RosyValue> {
    fn vezero(&mut self, n: usize, thresh: f64) {
        for cell in self.iter_mut().take(n) {
            vezero_cell(cell, thresh);
        }
    }
}

impl VezeroDst for RosyValue {
    fn vezero(&mut self, n: usize, thresh: f64) {
        match self {
            RosyValue::VE(xs) => {
                let end = n.min(xs.len());
                vezero_components(&mut xs[..end], thresh);
            }
            RosyValue::Arr(cells) => {
                for cell in cells.iter_mut().take(n) {
                    vezero_cell(cell, thresh);
                }
            }
            other => {
                if n > 0 {
                    vezero_cell(other, thresh);
                }
            }
        }
    }
}

pub fn rosy_vezero(v: &mut impl VezeroDst, n: impl IntoF64, thresh: impl AsF64) {
    let n = rosy_as_usize(&n.into_f64());
    let thresh = thresh.as_f64_val().abs();
    v.vezero(n, thresh);
}

pub fn rosy_veunit(v: &impl PolvalReSrc) -> Vec<f64> {
    let src = v.to_re_vec();
    let norm = src.iter().map(|x| x * x).sum::<f64>().sqrt();
    if norm == 0.0 {
        src
    } else {
        src.iter().map(|x| x / norm).collect()
    }
}

/// An output matrix of LINV/MBLOCK. Only the leading `n x n` block is
/// written; COSY leaves the rest of a larger array as it was.
pub trait ReBlockDst {
    fn store_re_block(&mut self, block: &[Vec<f64>], n: usize);
}
impl ReBlockDst for Vec<Vec<f64>> {
    fn store_re_block(&mut self, block: &[Vec<f64>], n: usize) {
        if self.len() < n {
            self.resize(n, Vec::new());
        }
        for (i, row) in self.iter_mut().enumerate().take(n) {
            if row.len() < n {
                row.resize(n, 0.0);
            }
            for (j, x) in row.iter_mut().enumerate().take(n) {
                *x = block[i][j];
            }
        }
    }
}
impl ReBlockDst for Vec<Vec<RosyValue>> {
    fn store_re_block(&mut self, block: &[Vec<f64>], n: usize) {
        if self.len() < n {
            self.resize(n, Vec::new());
        }
        for (i, row) in self.iter_mut().enumerate().take(n) {
            if row.len() < n {
                row.resize(n, RosyValue::RE(0.0));
            }
            for (j, x) in row.iter_mut().enumerate().take(n) {
                *x = RosyValue::RE(block[i][j]);
            }
        }
    }
}
impl ReBlockDst for RosyValue {
    fn store_re_block(&mut self, block: &[Vec<f64>], n: usize) {
        let mut rows: Vec<Vec<RosyValue>> = match self {
            RosyValue::Arr(rows) => rows
                .iter()
                .map(|row| match row {
                    RosyValue::Arr(v) => v.clone(),
                    other => vec![other.clone()],
                })
                .collect(),
            _ => Vec::new(),
        };
        rows.store_re_block(block, n);
        *self = RosyValue::Arr(rows.into_iter().map(RosyValue::Arr).collect());
    }
}
/// A 2-D real output array (DACODE, DACQLC), typed or untyped.
pub trait ReMatDst {
    fn load_re_mat(&self) -> Vec<Vec<f64>>;
    fn store_re_mat(&mut self, m: Vec<Vec<f64>>);
}
impl ReMatDst for Vec<Vec<f64>> {
    fn load_re_mat(&self) -> Vec<Vec<f64>> {
        self.clone()
    }
    fn store_re_mat(&mut self, m: Vec<Vec<f64>>) {
        *self = m;
    }
}
impl ReMatDst for Vec<Vec<RosyValue>> {
    fn load_re_mat(&self) -> Vec<Vec<f64>> {
        self.to_re_mat()
    }
    fn store_re_mat(&mut self, m: Vec<Vec<f64>>) {
        *self = m
            .into_iter()
            .map(|row| row.into_iter().map(RosyValue::RE).collect())
            .collect();
    }
}
impl ReMatDst for RosyValue {
    fn load_re_mat(&self) -> Vec<Vec<f64>> {
        self.to_re_mat()
    }
    fn store_re_mat(&mut self, m: Vec<Vec<f64>>) {
        *self = RosyValue::Arr(
            m.into_iter()
                .map(|row| RosyValue::Arr(row.into_iter().map(RosyValue::RE).collect()))
                .collect(),
        );
    }
}

/// Copy a matrix argument (typed or untyped) into `Vec<Vec<f64>>`.
pub fn rosy_re_mat(x: &impl AsReMat) -> Vec<Vec<f64>> {
    x.to_re_mat()
}

pub fn rosy_store_re_block(dst: &mut impl ReBlockDst, block: &[Vec<f64>], n: usize) {
    dst.store_re_block(block, n);
}

pub trait AsReMat {
    fn to_re_mat(&self) -> Vec<Vec<f64>>;
}
impl AsReMat for Vec<Vec<f64>> {
    fn to_re_mat(&self) -> Vec<Vec<f64>> {
        self.clone()
    }
}
impl AsReMat for Vec<Vec<RosyValue>> {
    fn to_re_mat(&self) -> Vec<Vec<f64>> {
        self.iter()
            .map(|row| row.iter().map(|x| x.as_f64()).collect())
            .collect()
    }
}
impl AsReMat for RosyValue {
    fn to_re_mat(&self) -> Vec<Vec<f64>> {
        match self {
            RosyValue::Arr(rows) => rows
                .iter()
                .map(|row| match row {
                    RosyValue::Arr(v) => v.iter().map(|x| x.as_f64()).collect(),
                    other => vec![other.as_f64()],
                })
                .collect(),
            _ => Vec::new(),
        }
    }
}
impl AsCdDst for Vec<RosyValue> {
    fn load_cd_vec(&self) -> Vec<CD> {
        self.as_cd_vec()
    }
    fn store_cd_vec(&mut self, v: Vec<CD>) {
        *self = v.into_iter().map(RosyValue::CD).collect();
    }
}
impl AsCdRef for Vec<f64> {
    fn as_cd_vec(&self) -> Vec<CD> {
        // A real argument to CPOLVAL is a complex with zero imaginary part.
        self.iter().copied().map(CD::constant).collect()
    }
}
impl AsCdDst for RosyValue {
    fn load_cd_vec(&self) -> Vec<CD> {
        self.as_cd_vec()
    }
    fn store_cd_vec(&mut self, v: Vec<CD>) {
        if v.len() == 1 {
            *self = RosyValue::CD(v.into_iter().next().unwrap());
        } else {
            *self = RosyValue::Arr(v.into_iter().map(RosyValue::CD).collect());
        }
    }
}

pub trait RosyIndexable {
    type Out: Clone;
    fn rosy_index(&self, idx: usize, name: &str) -> Self::Out;
}

impl<T: Clone + Default> RosyIndexable for Vec<T> {
    type Out = T;
    fn rosy_index(&self, idx: usize, name: &str) -> T {
        self.get(idx.wrapping_sub(1)).cloned().unwrap_or_else(|| {
            crate::strict::lossy(|| {
                format!(
                    "index {idx} of '{name}' (length {}) read as a default value",
                    self.len()
                )
            });
            T::default()
        })
    }
}

impl<T: Clone + Default> RosyIndexable for [T] {
    type Out = T;
    fn rosy_index(&self, idx: usize, name: &str) -> T {
        self.get(idx.wrapping_sub(1)).cloned().unwrap_or_else(|| {
            crate::strict::lossy(|| {
                format!(
                    "index {idx} of '{name}' (length {}) read as a default value",
                    self.len()
                )
            });
            T::default()
        })
    }
}

impl RosyIndexable for f64 {
    type Out = f64;
    fn rosy_index(&self, idx: usize, name: &str) -> f64 {
        if idx == 1 {
            *self
        } else {
            crate::strict::lossy(|| format!("index {idx} of scalar '{name}' read as 0"));
            0.0
        }
    }
}

impl<T: RosyIndexable + ?Sized> RosyIndexable for &T {
    type Out = T::Out;
    fn rosy_index(&self, idx: usize, name: &str) -> T::Out {
        (**self).rosy_index(idx, name)
    }
}

impl<T: RosyIndexable + ?Sized> RosyIndexable for &mut T {
    type Out = T::Out;
    fn rosy_index(&self, idx: usize, name: &str) -> T::Out {
        (**self).rosy_index(idx, name)
    }
}

impl RosyIndexable for RosyValue {
    type Out = RosyValue;
    fn rosy_index(&self, idx: usize, name: &str) -> RosyValue {
        match self {
            RosyValue::Arr(v) => v.rosy_index(idx, name),
            RosyValue::VE(v) => RosyValue::RE(v.rosy_index(idx, name)),
            other if idx == 1 => other.clone(),
            other => {
                crate::strict::lossy(|| {
                    format!("index {idx} of '{name}' ({}) read as 0", other.kind_name())
                });
                RosyValue::RE(0.0)
            }
        }
    }
}

#[inline(always)]
pub fn rosy_get<C: RosyIndexable + ?Sized>(
    container: &C,
    one_based: impl IntoF64,
    var_name: &str,
) -> C::Out {
    container.rosy_index(rosy_round_index(one_based.into_f64()), var_name)
}

/// A shared element of a nested array, for `A(I,J,K)` reads. The levels above
/// the last one are only walked, so they must not be cloned.
/// A missing element reads as the default, like [`RosyIndexable`].
pub trait RosyView {
    type Out: ?Sized;
    fn rosy_view(&self, idx: usize, name: &str) -> &Self::Out;
}

/// The value an out-of-range intermediate index reads as.
pub trait RosyViewDefault: 'static {
    fn view_default() -> &'static Self;
}
impl<U: 'static> RosyViewDefault for Vec<U> {
    fn view_default() -> &'static Self {
        const { &Vec::new() }
    }
}
impl RosyViewDefault for RosyValue {
    fn view_default() -> &'static Self {
        const { &RosyValue::RE(0.0) }
    }
}

impl<T: RosyViewDefault> RosyView for Vec<T> {
    type Out = T;
    fn rosy_view(&self, idx: usize, name: &str) -> &T {
        match self.get(idx.wrapping_sub(1)) {
            Some(found) => found,
            None => {
                crate::strict::lossy(|| {
                    format!(
                        "index {idx} of '{name}' (length {}) read as a default value",
                        self.len()
                    )
                });
                T::view_default()
            }
        }
    }
}
impl<T: RosyView + ?Sized> RosyView for &T {
    type Out = T::Out;
    fn rosy_view(&self, idx: usize, name: &str) -> &T::Out {
        (**self).rosy_view(idx, name)
    }
}
impl<T: RosyView + ?Sized> RosyView for &mut T {
    type Out = T::Out;
    fn rosy_view(&self, idx: usize, name: &str) -> &T::Out {
        (**self).rosy_view(idx, name)
    }
}

#[inline(always)]
pub fn rosy_view<'a, C: RosyView + ?Sized>(
    container: &'a C,
    one_based: impl IntoF64,
    var_name: &str,
) -> &'a C::Out {
    container.rosy_view(rosy_round_index(one_based.into_f64()), var_name)
}

/// [`RosyIndexable`] for a consumer that only borrows the element. In range
/// it is the element itself. `Y(I)-Y(K)` on DA cells cloned both series.
pub trait RosyIndexRef {
    type Out: Clone;
    fn rosy_index_ref(&self, idx: usize, name: &str) -> std::borrow::Cow<'_, Self::Out>;
}
impl<T: Clone + Default> RosyIndexRef for Vec<T> {
    type Out = T;
    fn rosy_index_ref(&self, idx: usize, name: &str) -> std::borrow::Cow<'_, T> {
        match self.get(idx.wrapping_sub(1)) {
            Some(found) => std::borrow::Cow::Borrowed(found),
            None => {
                crate::strict::lossy(|| {
                    format!(
                        "index {idx} of '{name}' (length {}) read as a default value",
                        self.len()
                    )
                });
                std::borrow::Cow::Owned(T::default())
            }
        }
    }
}
impl<T: Clone + Default> RosyIndexRef for [T] {
    type Out = T;
    fn rosy_index_ref(&self, idx: usize, name: &str) -> std::borrow::Cow<'_, T> {
        match self.get(idx.wrapping_sub(1)) {
            Some(found) => std::borrow::Cow::Borrowed(found),
            None => {
                crate::strict::lossy(|| {
                    format!(
                        "index {idx} of '{name}' (length {}) read as a default value",
                        self.len()
                    )
                });
                std::borrow::Cow::Owned(T::default())
            }
        }
    }
}
impl RosyIndexRef for f64 {
    type Out = f64;
    fn rosy_index_ref(&self, idx: usize, name: &str) -> std::borrow::Cow<'_, f64> {
        std::borrow::Cow::Owned(self.rosy_index(idx, name))
    }
}
impl RosyIndexRef for RosyValue {
    type Out = RosyValue;
    fn rosy_index_ref(&self, idx: usize, name: &str) -> std::borrow::Cow<'_, RosyValue> {
        match self {
            RosyValue::Arr(v) => v.rosy_index_ref(idx, name),
            other if idx == 1 && !matches!(other, RosyValue::VE(_)) => {
                std::borrow::Cow::Borrowed(other)
            }
            other => std::borrow::Cow::Owned(other.rosy_index(idx, name)),
        }
    }
}
impl<T: RosyIndexRef + ?Sized> RosyIndexRef for &T {
    type Out = T::Out;
    fn rosy_index_ref(&self, idx: usize, name: &str) -> std::borrow::Cow<'_, T::Out> {
        (**self).rosy_index_ref(idx, name)
    }
}
impl<T: RosyIndexRef + ?Sized> RosyIndexRef for &mut T {
    type Out = T::Out;
    fn rosy_index_ref(&self, idx: usize, name: &str) -> std::borrow::Cow<'_, T::Out> {
        (**self).rosy_index_ref(idx, name)
    }
}

#[inline(always)]
pub fn rosy_get_ref<'a, C: RosyIndexRef + ?Sized>(
    container: &'a C,
    one_based: impl IntoF64,
    var_name: &str,
) -> std::borrow::Cow<'a, C::Out> {
    container.rosy_index_ref(rosy_round_index(one_based.into_f64()), var_name)
}

pub trait RosyMutIndexable {
    type Out: Default;
    fn rosy_index_mut(&mut self, idx: usize, name: &str) -> &mut Self::Out;
}

impl<T: Default> RosyMutIndexable for Vec<T> {
    type Out = T;
    fn rosy_index_mut(&mut self, idx: usize, name: &str) -> &mut T {
        if idx == 0 {
            panic!("Index 0 into '{name}' is out of bounds — Rosy uses 1-based indexing");
        }
        if idx > self.len() {
            // An unsized array (`VARIABLE X;`) can only grow.
            if !self.is_empty() {
                crate::strict::lossy(|| {
                    format!(
                        "write to index {idx} of '{name}' (length {}) grew the array",
                        self.len()
                    )
                });
            }
            self.resize_with(idx, T::default);
        }
        &mut self[idx - 1]
    }
}
impl<T: Default> RosyMutIndexable for &mut Vec<T> {
    type Out = T;
    fn rosy_index_mut(&mut self, idx: usize, name: &str) -> &mut T {
        (**self).rosy_index_mut(idx, name)
    }
}
impl RosyMutIndexable for &mut RosyValue {
    type Out = RosyValue;
    fn rosy_index_mut(&mut self, idx: usize, name: &str) -> &mut RosyValue {
        (**self).rosy_index_mut(idx, name)
    }
}

impl RosyMutIndexable for f64 {
    type Out = f64;
    fn rosy_index_mut(&mut self, idx: usize, name: &str) -> &mut f64 {
        if idx != 1 {
            panic!("Index {idx} into scalar '{name}'");
        }
        self
    }
}

impl RosyMutIndexable for RosyValue {
    type Out = RosyValue;
    fn rosy_index_mut(&mut self, idx: usize, name: &str) -> &mut RosyValue {
        if idx == 0 {
            panic!("Index 0 into '{name}' is out of bounds — Rosy uses 1-based indexing");
        }
        if let RosyValue::VE(v) = self {
            let arr = std::mem::take(v).into_iter().map(RosyValue::RE).collect();
            *self = RosyValue::Arr(arr);
        }
        if !matches!(self, RosyValue::Arr(_)) && idx != 1 {
            let old = std::mem::replace(self, RosyValue::RE(0.0));
            *self = RosyValue::Arr(vec![old]);
        }
        match self {
            RosyValue::Arr(v) => {
                if idx > v.len() {
                    // An unsized array (`VARIABLE X;`) can only grow.
                    if !v.is_empty() {
                        crate::strict::lossy(|| {
                            format!(
                                "write to index {idx} of '{name}' (length {}) grew the array",
                                v.len()
                            )
                        });
                    }
                    v.resize(idx, RosyValue::RE(0.0));
                }
                &mut v[idx - 1]
            }
            other if idx == 1 => other,
            other => panic!(
                "cannot mutably index {} '{}' at {}",
                other.kind_name(),
                name,
                idx
            ),
        }
    }
}

#[inline(always)]
pub fn rosy_get_mut<'a, C: RosyMutIndexable + ?Sized>(
    container: &'a mut C,
    one_based: impl IntoF64,
    var_name: &str,
) -> &'a mut C::Out {
    container.rosy_index_mut(rosy_round_index(one_based.into_f64()), var_name)
}

pub type RE = f64;
pub type ST = String;
pub type LO = bool;
pub type CM = num_complex::Complex64;
pub type VE = Vec<f64>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RosyType {
    pub base_type: RosyBaseType,
    pub dimensions: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RosyBaseType {
    RE,
    ST,
    LO,
    CM,
    VE,
    DA,
    CD,
    ANY,
}
impl std::fmt::Display for RosyBaseType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RosyBaseType::RE => write!(f, "RE"),
            RosyBaseType::ST => write!(f, "ST"),
            RosyBaseType::LO => write!(f, "LO"),
            RosyBaseType::CM => write!(f, "CM"),
            RosyBaseType::VE => write!(f, "VE"),
            RosyBaseType::DA => write!(f, "DA"),
            RosyBaseType::CD => write!(f, "CD"),
            RosyBaseType::ANY => write!(f, "ANY"),
        }
    }
}
impl std::fmt::Display for RosyType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.dimensions == 0 {
            write!(f, "({})", self.base_type)
        } else {
            write!(f, "({} {}D)", self.base_type, self.dimensions)
        }
    }
}
impl RosyType {
    pub const fn new(base_type: RosyBaseType, dimensions: usize) -> Self {
        RosyType {
            base_type,
            dimensions,
        }
    }

    #[allow(non_snake_case)]
    pub const fn RE() -> Self {
        Self::new(RosyBaseType::RE, 0)
    }
    #[allow(non_snake_case)]
    pub const fn ST() -> Self {
        Self::new(RosyBaseType::ST, 0)
    }
    #[allow(non_snake_case)]
    pub const fn LO() -> Self {
        Self::new(RosyBaseType::LO, 0)
    }
    #[allow(non_snake_case)]
    pub const fn CM() -> Self {
        Self::new(RosyBaseType::CM, 0)
    }
    #[allow(non_snake_case)]
    pub const fn VE() -> Self {
        Self::new(RosyBaseType::VE, 0)
    }
    #[allow(non_snake_case)]
    pub const fn DA() -> Self {
        Self::new(RosyBaseType::DA, 0)
    }
    #[allow(non_snake_case)]
    pub const fn CD() -> Self {
        Self::new(RosyBaseType::CD, 0)
    }
    #[allow(non_snake_case)]
    pub const fn ANY() -> Self {
        Self::new(RosyBaseType::ANY, 0)
    }

    pub fn is_any(&self) -> bool {
        self.base_type == RosyBaseType::ANY
    }

    /// Returns true if this type implements Copy in Rust (cheap to duplicate).
    /// RE (f64), LO (bool), CM (Complex64) are Copy at dimension 0.
    /// All array types (dimensions > 0) are non-Copy (Vec<...>).
    pub fn is_copy(&self) -> bool {
        if self.dimensions > 0 {
            return false; // arrays are Vec<...>, not Copy
        }
        matches!(
            self.base_type,
            RosyBaseType::RE | RosyBaseType::LO | RosyBaseType::CM
        )
    }

    pub fn as_rust_type(&self) -> String {
        let base = match self.base_type {
            RosyBaseType::RE => "f64",
            RosyBaseType::ST => "String",
            RosyBaseType::LO => "bool",
            RosyBaseType::CM => "num_complex::Complex64",
            RosyBaseType::VE => "Vec<f64>",
            RosyBaseType::DA => "DA",
            RosyBaseType::CD => "CD",
            RosyBaseType::ANY => "RosyValue",
        }
        .to_string();

        if self.dimensions == 0 {
            base
        } else {
            let mut result = base;
            for _ in 0..self.dimensions {
                result = format!("Vec<{}>", result);
            }
            result
        }
    }
}
impl TryFrom<&str> for RosyBaseType {
    type Error = anyhow::Error;
    fn try_from(value: &str) -> Result<RosyBaseType, Self::Error> {
        match value {
            "RE" => Ok(RosyBaseType::RE),
            "ST" => Ok(RosyBaseType::ST),
            "LO" => Ok(RosyBaseType::LO),
            "CM" => Ok(RosyBaseType::CM),
            "VE" => Ok(RosyBaseType::VE),
            "DA" => Ok(RosyBaseType::DA),
            "CD" => Ok(RosyBaseType::CD),
            _ => Err(anyhow::anyhow!("Can't convert {} to a Rosy type", value)),
        }
    }
}

#[cfg(test)]
mod cd_coerce_tests {
    use super::*;

    #[serial_test::serial]
    #[test]
    fn da_cell_is_visible_to_cdnfda() -> anyhow::Result<()> {
        crate::taylor::cleanup_taylor();
        crate::taylor::init_taylor(3, 4)?;
        let da = DA::variable(1)?;
        let cell = RosyValue::DA(da.clone());
        let cds = cell.as_cd_vec();
        assert_eq!(cds.len(), 1);
        assert!(cds[0].constant_part().norm() == 0.0);

        let mut dst = RosyValue::RE(0.0);
        dst.store_cd_vec(vec![CD::from_da(&da)]);
        assert!(matches!(dst, RosyValue::CD(_)));

        crate::taylor::cleanup_taylor();
        Ok(())
    }
}

#[cfg(test)]
mod vezero_tests {
    use super::*;

    #[test]
    fn vezero_plain_ve_zeros_over_threshold() {
        let mut v = vec![0.001, 5.0, 0.0001];
        rosy_vezero(&mut v, 3.0, 0.01);
        assert_eq!(v, vec![0.001, 0.0, 0.0001]);
    }

    #[test]
    fn vezero_array_of_ves_keeps_particle_vectors() {
        // PART-style layout: one VE per coordinate, each VE is all rays.
        // ray 0 is the reference at 0. old code collapsed every VE to that 0.
        let mut part = vec![
            RosyValue::VE(vec![0.0, 0.001, 0.005, 0.012]),
            RosyValue::VE(vec![0.0, 0.0, 0.0, 0.0]),
            RosyValue::VE(vec![0.0, 0.001, 0.002, 0.005]),
            RosyValue::VE(vec![0.0, 0.0, 0.0, 0.0]),
        ];
        rosy_vezero(&mut part, 4.0, 0.05);
        match &part[0] {
            RosyValue::VE(xs) => assert_eq!(xs, &vec![0.0, 0.001, 0.005, 0.012]),
            other => panic!("expected VE, got {}", other.kind_name()),
        }
        rosy_vezero(&mut part, 4.0, 0.01);
        match &part[0] {
            RosyValue::VE(xs) => assert_eq!(xs, &vec![0.0, 0.001, 0.005, 0.0]),
            other => panic!("expected VE, got {}", other.kind_name()),
        }
        match &part[2] {
            RosyValue::VE(xs) => assert_eq!(xs, &vec![0.0, 0.001, 0.002, 0.005]),
            other => panic!("expected VE, got {}", other.kind_name()),
        }
    }
}

/// Borrowed array reads answer as the cloning reads did, out of range included.
#[cfg(test)]
mod view_tests {
    use super::*;

    #[test]
    fn views_and_refs_match_rosy_get() {
        let grid: Vec<Vec<Vec<f64>>> = vec![vec![vec![1.0, 2.0], vec![3.0]], vec![vec![4.0]]];
        for (i, j, k) in [
            (1, 1, 2),
            (1, 2, 1),
            (2, 1, 1),
            (3, 1, 1),
            (1, 3, 1),
            (1, 1, 9),
        ] {
            let cloned = rosy_get(
                &rosy_get(&rosy_get(&grid, i as f64, "g"), j as f64, "g"),
                k as f64,
                "g",
            );
            let viewed = rosy_get(
                rosy_view(rosy_view(&grid, i as f64, "g"), j as f64, "g"),
                k as f64,
                "g",
            );
            let borrowed = *rosy_get_ref(
                rosy_view(rosy_view(&grid, i as f64, "g"), j as f64, "g"),
                k as f64,
                "g",
            );
            assert_eq!(cloned, viewed, "({i},{j},{k})");
            assert_eq!(cloned, borrowed, "({i},{j},{k})");
        }
        let cells = vec![RosyValue::RE(1.0), RosyValue::VE(vec![5.0, 6.0])];
        for (i, j) in [(1, 1), (1, 2), (2, 1), (2, 2), (3, 1)] {
            let want = rosy_get(&rosy_get(&cells, i as f64, "c"), j as f64, "c");
            let got = rosy_get_ref(rosy_view(&cells, i as f64, "c"), j as f64, "c").into_owned();
            assert_eq!(want, got, "({i},{j})");
        }
    }
}

/// DA results stored into an untyped array (`Vec<RosyValue>`): element by
/// element like `store_da_vec`, a "no result" (DADIU's 0) as the real 0,
/// the rest of the array left alone. (COSY itself retypes the whole
/// variable; Rosy keeps the array.)
#[cfg(test)]
mod da_store_tests {
    use super::*;
    use serial_test::serial;

    #[test]
    #[serial]
    fn store_da_results_into_untyped_array() {
        crate::taylor::cleanup_taylor();
        crate::taylor::init_taylor(2, 1).unwrap();
        let x = DA::variable(1).unwrap();
        let mut arr = vec![RosyValue::RE(-7.0), RosyValue::RE(5.0), RosyValue::RE(9.0)];
        arr.store_da_results(vec![None, Some(x.clone())]);
        assert!(matches!(arr[0], RosyValue::RE(v) if v == 0.0));
        assert!(matches!(&arr[1], RosyValue::DA(d) if *d == x));
        assert!(matches!(arr[2], RosyValue::RE(v) if v == 9.0));
        assert_eq!(arr.len(), 3);
        let mut short = vec![RosyValue::RE(1.0)];
        short.store_da_results(vec![Some(x.clone()), None]);
        assert_eq!(short.len(), 2);
        assert!(matches!(short[1], RosyValue::RE(v) if v == 0.0));
        crate::taylor::cleanup_taylor();
    }

    // A plain DA variable as an in/out argument hands its value in.
    #[test]
    #[serial]
    fn da_as_output_loads_its_value() {
        crate::taylor::cleanup_taylor();
        crate::taylor::init_taylor(2, 1).unwrap();
        let x = DA::variable(1).unwrap();
        let v = AsDaDst::load_da_vec(&x);
        assert_eq!(v.len(), 1);
        assert!(v[0] == x);
        crate::taylor::cleanup_taylor();
    }
}
