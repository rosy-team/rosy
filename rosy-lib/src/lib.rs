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
#[cfg(feature = "mpi")]
mod mpi_buffers;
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

/// `CM(X)`, `LO(X)` and `VE(X)` of an untyped cell already give a CM, LO or
/// VE, but the transpiler unwraps any call with an untyped argument as if
/// it gave a cell (`.expect_cm()`), so `CM(-1&Z)` on the dynamic path didn't
/// compile (rosy-team/rosy#123 finding 60). On the plain value these are
/// the value itself, like `expect_re` on an f64.
pub trait ExpectLoExt {
    fn expect_lo(self) -> anyhow::Result<bool>;
}
impl ExpectLoExt for bool {
    fn expect_lo(self) -> anyhow::Result<bool> {
        Ok(self)
    }
}
pub trait ExpectCmExt {
    fn expect_cm(self) -> anyhow::Result<CM>;
}
impl ExpectCmExt for CM {
    fn expect_cm(self) -> anyhow::Result<CM> {
        Ok(self)
    }
}
pub trait ExpectVeExt {
    fn expect_ve(self) -> anyhow::Result<VE>;
}
impl ExpectVeExt for VE {
    fn expect_ve(self) -> anyhow::Result<VE> {
        Ok(self)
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
/// Text as a number, COSY's way: blanks around it are ignored and a Fortran
/// `D` exponent counts like `E` ('1D2' is 100, '-.5D1' is -5). Text that
/// isn't a number is `None`; COSY reads it as 0 (STCRE 'ABC' and RE('ABC')
/// both give 0). Like COSY's Fortran read, 'INF' and 'NAN' are infinity
/// and NaN.
pub fn rosy_parse_real(s: &str) -> Option<f64> {
    s.trim().replace(['D', 'd'], "E").parse().ok()
}

impl AsF64 for String {
    fn as_f64_val(&self) -> f64 {
        rosy_parse_real(self).unwrap_or_else(|| {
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

/// The resonance array of CDNF, in COSY's element order: a 2-D array
/// RES(3, N) is read column by column (RES(1,1), RES(2,1), RES(3,1),
/// RES(1,2), ...), so triplet I is RES(1..3, I); a 1-D array or vector is
/// read as it is.
pub trait CdnfResSrc {
    fn to_res_flat(&self) -> Vec<f64>;
}
fn column_major(rows: &[Vec<f64>]) -> Vec<f64> {
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut out = Vec::with_capacity(rows.len() * width);
    for i in 0..width {
        for row in rows {
            out.push(row.get(i).copied().unwrap_or(0.0));
        }
    }
    out
}
impl CdnfResSrc for Vec<f64> {
    fn to_res_flat(&self) -> Vec<f64> {
        self.clone()
    }
}
impl CdnfResSrc for Vec<RosyValue> {
    fn to_res_flat(&self) -> Vec<f64> {
        if !self.is_empty() && self.iter().all(|x| matches!(x, RosyValue::Arr(_))) {
            column_major(&self.iter().map(|x| x.to_re_vec()).collect::<Vec<_>>())
        } else {
            self.to_re_vec()
        }
    }
}
impl CdnfResSrc for Vec<Vec<f64>> {
    fn to_res_flat(&self) -> Vec<f64> {
        column_major(self)
    }
}
impl CdnfResSrc for Vec<Vec<RosyValue>> {
    fn to_res_flat(&self) -> Vec<f64> {
        column_major(&self.iter().map(|r| r.to_re_vec()).collect::<Vec<_>>())
    }
}
impl CdnfResSrc for RosyValue {
    fn to_res_flat(&self) -> Vec<f64> {
        match self {
            RosyValue::Arr(v) => v.to_res_flat(),
            other => other.to_re_vec(),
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

/// The DA (or CD, RE, CM) input of a COSY-form DA procedure (DADER,
/// DASCL, DASGN, DANORO, DANORS in a `.fox` program). The procedure
/// looks at the value's type at run time, as COSY does.
pub trait DaCdSrc {
    fn da_cd_value(&self) -> RosyValue;
}
impl DaCdSrc for f64 {
    fn da_cd_value(&self) -> RosyValue {
        RosyValue::RE(*self)
    }
}
impl DaCdSrc for CM {
    fn da_cd_value(&self) -> RosyValue {
        RosyValue::CM(*self)
    }
}
impl DaCdSrc for DA {
    fn da_cd_value(&self) -> RosyValue {
        RosyValue::DA(self.clone())
    }
}
impl DaCdSrc for CD {
    fn da_cd_value(&self) -> RosyValue {
        RosyValue::CD(self.clone())
    }
}
impl DaCdSrc for RosyValue {
    fn da_cd_value(&self) -> RosyValue {
        self.clone()
    }
}

/// The DA or CD result of a COSY-form DA procedure: an untyped cell takes
/// either; a DA variable takes a DA, a CD variable a DA or CD. There is no
/// impl for a real, so a result is never silently dropped.
pub trait DaCdDst {
    fn store_da_cd(&mut self, v: RosyValue) -> anyhow::Result<()>;
}
impl DaCdDst for RosyValue {
    fn store_da_cd(&mut self, v: RosyValue) -> anyhow::Result<()> {
        *self = v;
        Ok(())
    }
}
impl DaCdDst for DA {
    fn store_da_cd(&mut self, v: RosyValue) -> anyhow::Result<()> {
        match v {
            RosyValue::DA(d) => *self = d,
            other => anyhow::bail!(
                "a {} result cannot be stored in a DA variable",
                other.kind_name()
            ),
        }
        Ok(())
    }
}
impl DaCdDst for CD {
    fn store_da_cd(&mut self, v: RosyValue) -> anyhow::Result<()> {
        match v {
            RosyValue::DA(d) => *self = CD::from_da(&d),
            RosyValue::CD(c) => *self = c,
            other => anyhow::bail!(
                "a {} result cannot be stored in a CD variable",
                other.kind_name()
            ),
        }
        Ok(())
    }
}

/// An array whose first elements a COSY-form DA procedure sets to reals
/// (the signs of DASGN, the norms of DANORO/DANORS). Elements past the
/// written ones keep their values, as in COSY.
pub trait ReCellsDst {
    /// Whether this is an array (DANORO/DANORS stop otherwise).
    fn is_re_array(&self) -> bool;
    /// Set elements 1..=values.len(); an array that is too short stops
    /// the program (COSY would write past its end).
    fn set_re_cells(&mut self, values: &[f64]) -> anyhow::Result<()>;
}
fn re_cells_too_short(n: usize, len: usize) -> anyhow::Error {
    anyhow::anyhow!("ARRAY INDEX OUT OF BOUND: index {n}, bound {len}")
}
/// A real or a vector where an array belongs is not an array: COSY stops
/// in DANORO/DANORS (`4TH ARGUMENT IS NOT ARRAY.`, also for a vector,
/// probe fx_daforms_e7.fox), and in DASGN it writes the signs into the
/// variables declared after it (probes fx_daforms_e8/e9.fox), which Rosy
/// cannot do, so Rosy stops there too. A run-time stop rather than a
/// compile error, like COSY's.
impl ReCellsDst for f64 {
    fn is_re_array(&self) -> bool {
        false
    }
    fn set_re_cells(&mut self, _values: &[f64]) -> anyhow::Result<()> {
        anyhow::bail!("a RE is not an array")
    }
}
/// A vector (`VARIABLE V 10; V := 1&2&3;`), not an array of reals.
impl ReCellsDst for Vec<f64> {
    fn is_re_array(&self) -> bool {
        false
    }
    fn set_re_cells(&mut self, _values: &[f64]) -> anyhow::Result<()> {
        anyhow::bail!("a VE is not an array")
    }
}
impl ReCellsDst for Vec<RosyValue> {
    fn is_re_array(&self) -> bool {
        true
    }
    fn set_re_cells(&mut self, values: &[f64]) -> anyhow::Result<()> {
        if values.len() > self.len() {
            return Err(re_cells_too_short(values.len(), self.len()));
        }
        for (cell, &x) in self.iter_mut().zip(values) {
            *cell = RosyValue::RE(x);
        }
        Ok(())
    }
}
impl ReCellsDst for RosyValue {
    fn is_re_array(&self) -> bool {
        matches!(self, RosyValue::Arr(_))
    }
    fn set_re_cells(&mut self, values: &[f64]) -> anyhow::Result<()> {
        match self {
            RosyValue::Arr(cells) => cells.set_re_cells(values),
            other => anyhow::bail!("a {} is not an array", other.kind_name()),
        }
    }
}

/// `SUBSTR S I1 I2 T`: the bytes I1..I2 of S, COSY's way (from probes of
/// Intel COSY 10.2): both bounds are rounded to the nearest whole number,
/// reversed bounds are swapped ('ABCDEF' 6 1 gives 'ABCDEF'), they are
/// clamped to 1..=length ('ABCDEF' 4 9 gives 'DEF', 0 2 gives 'AB'), and
/// a range wholly outside gives '' (7 9). Bytes, like COSY: see
/// `operators::extract::byte_substring`.
pub fn rosy_substr(src: &str, first: impl IntoF64, last: impl IntoF64) -> String {
    let (a, b) = (first.into_f64().round(), last.into_f64().round());
    let lo = a.min(b).max(1.0);
    let hi = a.max(b).min(src.len() as f64);
    if lo > hi {
        return String::new();
    }
    crate::operators::extract::byte_substring(src, lo as usize - 1, hi as usize)
}

/// `VELGET V I X`: the I-th component of V. Like COSY, I is rounded to the
/// nearest whole number, and an index outside 1..=length stops the program
/// (`$$$ ERROR IN VELGET, INDEX IS OUT OF BOUND / INDEX, BOUND = 4, 3`).
/// A real is a vector of length 1.
pub fn rosy_velget(v: &impl PolvalReSrc, idx: impl IntoF64) -> anyhow::Result<f64> {
    let src = v.to_re_vec();
    let i = rosy_round_index(idx.into_f64());
    if i < 1 || i > src.len() {
        anyhow::bail!(
            "VELGET: index is out of bound: index {i}, bound {}",
            src.len()
        );
    }
    Ok(src[i - 1])
}

/// The components of one vector of the array, for VEZERO: a VE, a real
/// (one component), or an array of real cells (how an ANY array element
/// holds a vector after `VA(1) := 1&2&3`).
fn vezero_parts_mut(v: &mut RosyValue) -> Vec<&mut f64> {
    match v {
        RosyValue::VE(xs) => xs.iter_mut().collect(),
        RosyValue::RE(x) => vec![x],
        RosyValue::Arr(cells) => cells
            .iter_mut()
            .filter_map(|c| match c {
                RosyValue::RE(x) => Some(x),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// COSY's VEZERO over vectors given as their components: component j is
/// particle j; if |component j| exceeds the threshold in any of the
/// vectors, particle j is zeroed in all of them (a lost particle is cut
/// everywhere).
fn vezero_lost_particles(vectors: &mut [Vec<&mut f64>], thresh: f64) {
    let width = vectors.iter().map(|v| v.len()).max().unwrap_or(0);
    let mut lost = vec![false; width];
    for v in vectors.iter() {
        for (j, x) in v.iter().enumerate() {
            if x.abs() > thresh {
                lost[j] = true;
            }
        }
    }
    for v in vectors.iter_mut() {
        for (x, &l) in v.iter_mut().zip(&lost) {
            if l {
                **x = 0.0;
            }
        }
    }
}

/// `VEZERO A N T`: in the first N vectors of the array A, zero every
/// particle (component index) whose absolute value exceeds T in any of
/// them, like COSY ("to prevent overflow due to lost particles"; cosy.fox
/// uses it as `{IF >CLIM, CUT THE PARTICLE}`). From probes of Intel COSY
/// 10.2: only the first N vectors are looked at and changed, the test is
/// strict (|x| = T is kept), T is used as given (a negative T zeroes
/// everything), and vectors of different lengths keep their lengths. An
/// element of the array that is a real counts as a vector of length 1.
///
/// COSY only takes an array; Rosy also takes a single vector, as before:
/// its first N components are zeroed where they exceed T.
pub trait VezeroDst {
    fn vezero(&mut self, n: usize, thresh: f64);
}

impl VezeroDst for Vec<f64> {
    fn vezero(&mut self, n: usize, thresh: f64) {
        let end = n.min(self.len());
        for x in &mut self[..end] {
            if x.abs() > thresh {
                *x = 0.0;
            }
        }
    }
}

impl VezeroDst for Vec<Vec<f64>> {
    fn vezero(&mut self, n: usize, thresh: f64) {
        let end = n.min(self.len());
        let mut vectors: Vec<Vec<&mut f64>> = self[..end]
            .iter_mut()
            .map(|v| v.iter_mut().collect())
            .collect();
        vezero_lost_particles(&mut vectors, thresh);
    }
}

impl VezeroDst for Vec<RosyValue> {
    fn vezero(&mut self, n: usize, thresh: f64) {
        let end = n.min(self.len());
        let mut vectors: Vec<Vec<&mut f64>> =
            self[..end].iter_mut().map(vezero_parts_mut).collect();
        vezero_lost_particles(&mut vectors, thresh);
    }
}

impl VezeroDst for RosyValue {
    fn vezero(&mut self, n: usize, thresh: f64) {
        match self {
            RosyValue::VE(xs) => xs.vezero(n, thresh),
            RosyValue::Arr(cells) => cells.vezero(n, thresh),
            other => {
                if n > 0 {
                    vezero_lost_particles(&mut [vezero_parts_mut(other)], thresh);
                }
            }
        }
    }
}

/// `VEZERO A N T` on an array of reals: each element is a vector of length
/// 1 (particle 1), so if any of the first N exceeds T, all N are zeroed
/// (Intel COSY 10.2, probe fx_runtime_vezre: 1, 500, 3 with T = 100 gives
/// 0, 0, 0). The compiler calls this for a typed RE array, whose Rust type
/// is the same as a vector's.
pub fn rosy_vezero_reals(v: &mut [f64], n: impl IntoF64, thresh: impl AsF64) {
    let n = rosy_as_usize(&n.into_f64()).min(v.len());
    let thresh = thresh.as_f64_val();
    let mut vectors: Vec<Vec<&mut f64>> = v[..n].iter_mut().map(|x| vec![x]).collect();
    vezero_lost_particles(&mut vectors, thresh);
}

/// `VEZERO V N T` on a single vector (Rosy's extension; COSY wants an
/// array): its first N components are zeroed where they exceed T. The
/// compiler calls this for a variable declared without dimensions, which
/// holds one vector. In an ANY cell a vector is an array of real cells
/// (`From<VE> for RosyValue`), the same shape as a COSY array of reals, so
/// only the declaration can tell them apart.
pub trait VezeroVectorDst {
    fn vezero_vector(&mut self, n: usize, thresh: f64);
}

impl VezeroVectorDst for Vec<f64> {
    fn vezero_vector(&mut self, n: usize, thresh: f64) {
        self.vezero(n, thresh);
    }
}

impl VezeroVectorDst for RosyValue {
    fn vezero_vector(&mut self, n: usize, thresh: f64) {
        for x in vezero_parts_mut(self).into_iter().take(n) {
            if x.abs() > thresh {
                *x = 0.0;
            }
        }
    }
}

pub fn rosy_vezero_vector(v: &mut impl VezeroVectorDst, n: impl IntoF64, thresh: impl AsF64) {
    let n = rosy_as_usize(&n.into_f64());
    v.vezero_vector(n, thresh.as_f64_val());
}

pub fn rosy_vezero(v: &mut impl VezeroDst, n: impl IntoF64, thresh: impl AsF64) {
    let n = rosy_as_usize(&n.into_f64());
    v.vezero(n, thresh.as_f64_val());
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
/// DACODE's result array: element k receives the exponents of monomial
/// k. COSY makes each element a VE (a RE when there is one variable); a
/// typed 2-D RE or VE array gets them as row k: a shorter row (an empty
/// VE element) grows to one entry per variable, a longer one keeps its
/// entries after the last variable (a typed 2-D RE row keeps its declared
/// length; both have the same Rust type, so they can't be told apart).
/// An array with fewer elements than monomials, or a destination that is
/// not an array, is an error, as in COSY.
pub trait DacodeDst {
    fn store_exponents(&mut self, rows: Vec<Vec<f64>>) -> anyhow::Result<()>;
}
fn dacode_room(have: usize, need: usize) -> anyhow::Result<()> {
    if have < need {
        anyhow::bail!("DACODE: the result array has {have} elements but {need} are needed");
    }
    Ok(())
}
impl DacodeDst for Vec<Vec<f64>> {
    fn store_exponents(&mut self, rows: Vec<Vec<f64>>) -> anyhow::Result<()> {
        dacode_room(self.len(), rows.len())?;
        for (dst, row) in self.iter_mut().zip(rows) {
            if dst.len() < row.len() {
                dst.resize(row.len(), 0.0);
            }
            dst[..row.len()].copy_from_slice(&row);
        }
        Ok(())
    }
}
impl DacodeDst for Vec<Vec<RosyValue>> {
    fn store_exponents(&mut self, rows: Vec<Vec<f64>>) -> anyhow::Result<()> {
        dacode_room(self.len(), rows.len())?;
        for (dst, row) in self.iter_mut().zip(rows) {
            if dst.len() < row.len() {
                dst.resize(row.len(), RosyValue::RE(0.0));
            }
            for (d, x) in dst.iter_mut().zip(row) {
                *d = RosyValue::RE(x);
            }
        }
        Ok(())
    }
}
impl DacodeDst for Vec<RosyValue> {
    fn store_exponents(&mut self, rows: Vec<Vec<f64>>) -> anyhow::Result<()> {
        dacode_room(self.len(), rows.len())?;
        for (dst, row) in self.iter_mut().zip(rows) {
            *dst = match row[..] {
                [x] => RosyValue::RE(x),
                _ => RosyValue::VE(row),
            };
        }
        Ok(())
    }
}
impl DacodeDst for RosyValue {
    fn store_exponents(&mut self, rows: Vec<Vec<f64>>) -> anyhow::Result<()> {
        match self {
            RosyValue::Arr(a) => a.store_exponents(rows),
            other => anyhow::bail!(
                "DACODE: the 3rd argument must be an array, found a {} variable",
                other.kind_name()
            ),
        }
    }
}
/// A 2-D real output array (DACQLC), typed or untyped.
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

/// Stop on an array or vector index outside 1..=len, like COSY
/// (`$$$ ARRAY INDEX 1 OUT OF BOUND / INDEX, BOUND = 4, 3`). Rosy used to
/// read such an element as 0 (or a default) and to grow the array on a write
/// (rosy-team/rosy#123 findings 4 and 12).
#[cold]
#[inline(never)]
#[track_caller]
pub fn rosy_index_out_of_bound(name: &str, idx: usize, len: usize) -> ! {
    panic!("ARRAY INDEX OUT OF BOUND: index {idx} of '{name}', bound {len}");
}

/// COSY's copy of a value (`COPY` in foxy.f: DACOP for a DA, CDCOP for a
/// CD, a plain copy for everything else). COSY copies on every assignment
/// (`Y := X`, `A(I) := X`), on every array lookup (an `A(I)` read anywhere),
/// and for every procedure argument that is not a bare variable. The copy
/// of a DA drops the terms above the momentary DANOT order and the
/// coefficients below DAEPS; the copy of a CD only the terms above DANOT
/// ([`DA::cosy_cut`]). The arithmetic between copies does not cut: COSY
/// keeps `X+0`'s terms above DANOT until the sum is copied.
pub trait CosyCopy: Clone {
    /// The copy as a new value.
    #[inline(always)]
    fn cosy_copy(&self) -> Self {
        self.clone()
    }
    /// The copy, borrowing `self` when the copy would equal it.
    #[inline(always)]
    fn cosy_copy_ref(&self) -> std::borrow::Cow<'_, Self> {
        std::borrow::Cow::Borrowed(self)
    }
    /// The copy, reusing `self`.
    #[inline(always)]
    fn cosy_copy_owned(self) -> Self {
        self
    }
}
impl CosyCopy for f64 {}
impl CosyCopy for String {}
impl CosyCopy for bool {}
impl CosyCopy for num_complex::Complex64 {}
/// A nested array is walked level by level; the copy happens at the cell.
impl<T: CosyCopy> CosyCopy for Vec<T> {}
impl<T: taylor::DACoefficient> CosyCopy for taylor::da::DA<T> {
    #[inline]
    fn cosy_copy(&self) -> Self {
        if self.cosy_clean() {
            self.clone()
        } else {
            self.cosy_copied()
        }
    }
    #[inline(always)]
    fn cosy_copy_ref(&self) -> std::borrow::Cow<'_, Self> {
        if self.cosy_clean() {
            std::borrow::Cow::Borrowed(self)
        } else {
            std::borrow::Cow::Owned(self.cosy_copied())
        }
    }
    #[inline(always)]
    fn cosy_copy_owned(self) -> Self {
        self.cosy_cut_owned()
    }
}
impl CosyCopy for RosyValue {
    #[inline]
    fn cosy_copy(&self) -> Self {
        match self {
            RosyValue::DA(d) => RosyValue::DA(d.cosy_copy()),
            RosyValue::CD(d) => RosyValue::CD(d.cosy_copy()),
            other => other.clone(),
        }
    }
    #[inline(always)]
    fn cosy_copy_ref(&self) -> std::borrow::Cow<'_, Self> {
        let clean = match self {
            RosyValue::DA(d) => d.cosy_clean(),
            RosyValue::CD(d) => d.cosy_clean(),
            _ => true,
        };
        if clean {
            std::borrow::Cow::Borrowed(self)
        } else {
            std::borrow::Cow::Owned(self.cosy_copy())
        }
    }
    #[inline(always)]
    fn cosy_copy_owned(mut self) -> Self {
        match &mut self {
            RosyValue::DA(d) => d.cosy_cut(),
            RosyValue::CD(d) => d.cosy_cut(),
            _ => {}
        }
        self
    }
}

/// `value` as COSY's copy leaves it ([`CosyCopy`]): the generated code wraps
/// the value of an assignment, and an expression passed to a procedure, in
/// this.
#[inline(always)]
pub fn rosy_cosy_copy<T: CosyCopy>(value: T) -> T {
    value.cosy_copy_owned()
}

/// Read an element: `A(I)` for an array, `V(I)` for a vector. An index
/// outside 1..=len stops the program ([`rosy_index_out_of_bound`]).
pub trait RosyIndexable {
    type Out: Clone;
    fn rosy_index(&self, idx: usize, name: &str) -> Self::Out;
}

impl<T: CosyCopy> RosyIndexable for Vec<T> {
    type Out = T;
    fn rosy_index(&self, idx: usize, name: &str) -> T {
        match self.get(idx.wrapping_sub(1)) {
            Some(found) => found.cosy_copy(),
            None => rosy_index_out_of_bound(name, idx, self.len()),
        }
    }
}

impl<T: CosyCopy> RosyIndexable for [T] {
    type Out = T;
    fn rosy_index(&self, idx: usize, name: &str) -> T {
        match self.get(idx.wrapping_sub(1)) {
            Some(found) => found.cosy_copy(),
            None => rosy_index_out_of_bound(name, idx, self.len()),
        }
    }
}

impl RosyIndexable for f64 {
    type Out = f64;
    fn rosy_index(&self, idx: usize, name: &str) -> f64 {
        if idx == 1 {
            *self
        } else {
            rosy_index_out_of_bound(name, idx, 1)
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
            other if idx == 1 => other.cosy_copy(),
            _ => rosy_index_out_of_bound(name, idx, 1),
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
/// An index outside 1..=len stops the program, like [`RosyIndexable`].
pub trait RosyView {
    type Out: ?Sized;
    fn rosy_view(&self, idx: usize, name: &str) -> &Self::Out;
}

impl<T> RosyView for Vec<T> {
    type Out = T;
    fn rosy_view(&self, idx: usize, name: &str) -> &T {
        match self.get(idx.wrapping_sub(1)) {
            Some(found) => found,
            None => rosy_index_out_of_bound(name, idx, self.len()),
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
impl<T: CosyCopy> RosyIndexRef for Vec<T> {
    type Out = T;
    #[inline]
    fn rosy_index_ref(&self, idx: usize, name: &str) -> std::borrow::Cow<'_, T> {
        match self.get(idx.wrapping_sub(1)) {
            Some(found) => found.cosy_copy_ref(),
            None => rosy_index_out_of_bound(name, idx, self.len()),
        }
    }
}
impl<T: CosyCopy> RosyIndexRef for [T] {
    type Out = T;
    fn rosy_index_ref(&self, idx: usize, name: &str) -> std::borrow::Cow<'_, T> {
        match self.get(idx.wrapping_sub(1)) {
            Some(found) => found.cosy_copy_ref(),
            None => rosy_index_out_of_bound(name, idx, self.len()),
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
    #[inline]
    fn rosy_index_ref(&self, idx: usize, name: &str) -> std::borrow::Cow<'_, RosyValue> {
        match self {
            RosyValue::Arr(v) => v.rosy_index_ref(idx, name),
            other if idx == 1 && !matches!(other, RosyValue::VE(_)) => other.cosy_copy_ref(),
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

/// Write access to an element: `A(I) := ...`, `VELSET V I ...`.
///
/// Past the end of a sized array or vector, COSY stops (`$$$ ARRAY INDEX 1
/// OUT OF BOUND`, `$$$ ERROR IN VELSET, INDEX IS OUT OF BOUND`); so does
/// Rosy ([`rosy_index_out_of_bound`]). Rosy used to grow the array
/// (rosy-team/rosy#123 finding 12). Two exceptions grow instead:
/// - `grow`: the compiler passes it for an array declared without a size
///   (Rosy's `VARIABLE X;` then `X(1) := ...; X(2) := ...`) and for a
///   procedure argument, whose declaration it can't see ([`rosy_get_mut_grow`]);
/// - an empty container (length 0) grows on any write.
pub trait RosyMutIndexable {
    type Out: Default;
    fn rosy_index_mut(&mut self, idx: usize, name: &str, grow: bool) -> &mut Self::Out;
}

impl<T: Default> RosyMutIndexable for Vec<T> {
    type Out = T;
    fn rosy_index_mut(&mut self, idx: usize, name: &str, grow: bool) -> &mut T {
        if idx == 0 {
            panic!("Index 0 into '{name}' is out of bounds — Rosy uses 1-based indexing");
        }
        if idx > self.len() {
            if !grow && !self.is_empty() {
                rosy_index_out_of_bound(name, idx, self.len());
            }
            self.resize_with(idx, T::default);
        }
        &mut self[idx - 1]
    }
}
impl<T: Default> RosyMutIndexable for &mut Vec<T> {
    type Out = T;
    fn rosy_index_mut(&mut self, idx: usize, name: &str, grow: bool) -> &mut T {
        (**self).rosy_index_mut(idx, name, grow)
    }
}
impl RosyMutIndexable for &mut RosyValue {
    type Out = RosyValue;
    fn rosy_index_mut(&mut self, idx: usize, name: &str, grow: bool) -> &mut RosyValue {
        (**self).rosy_index_mut(idx, name, grow)
    }
}

impl RosyMutIndexable for f64 {
    type Out = f64;
    fn rosy_index_mut(&mut self, idx: usize, name: &str, _grow: bool) -> &mut f64 {
        if idx != 1 {
            panic!("Index {idx} into scalar '{name}'");
        }
        self
    }
}

impl RosyMutIndexable for RosyValue {
    type Out = RosyValue;
    fn rosy_index_mut(&mut self, idx: usize, name: &str, grow: bool) -> &mut RosyValue {
        if idx == 0 {
            panic!("Index 0 into '{name}' is out of bounds — Rosy uses 1-based indexing");
        }
        if let RosyValue::VE(v) = self {
            // Bounds are checked on the array below.
            let arr = std::mem::take(v).into_iter().map(RosyValue::RE).collect();
            *self = RosyValue::Arr(arr);
        }
        if !matches!(self, RosyValue::Arr(_)) && idx != 1 {
            // A single cell indexed past 1: an unsized ANY variable grows
            // into an array; anything else is out of bound (length 1).
            if !grow {
                rosy_index_out_of_bound(name, idx, 1);
            }
            let old = std::mem::replace(self, RosyValue::RE(0.0));
            *self = RosyValue::Arr(vec![old]);
        }
        match self {
            RosyValue::Arr(v) => {
                if idx > v.len() {
                    if !grow && !v.is_empty() {
                        rosy_index_out_of_bound(name, idx, v.len());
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

/// `A(I) := ...` on a sized array, and `VELSET`: past the end stops.
#[inline(always)]
pub fn rosy_get_mut<'a, C: RosyMutIndexable + ?Sized>(
    container: &'a mut C,
    one_based: impl IntoF64,
    var_name: &str,
) -> &'a mut C::Out {
    container.rosy_index_mut(rosy_round_index(one_based.into_f64()), var_name, false)
}

/// `A(I) := ...` on an array declared without a size, or a procedure
/// argument: past the end grows the array (see [`RosyMutIndexable`]).
#[inline(always)]
pub fn rosy_get_mut_grow<'a, C: RosyMutIndexable + ?Sized>(
    container: &'a mut C,
    one_based: impl IntoF64,
    var_name: &str,
) -> &'a mut C::Out {
    container.rosy_index_mut(rosy_round_index(one_based.into_f64()), var_name, true)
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
        // Ray 3 is lost (0.012 > 0.01 in the first vector), so COSY cuts it
        // in every vector (rosy-team/rosy#123 finding 48).
        match &part[2] {
            RosyValue::VE(xs) => assert_eq!(xs, &vec![0.0, 0.001, 0.002, 0.0]),
            other => panic!("expected VE, got {}", other.kind_name()),
        }
    }

    fn ves(rows: &[&[f64]]) -> Vec<RosyValue> {
        rows.iter().map(|r| RosyValue::VE(r.to_vec())).collect()
    }

    fn plain(cells: &[RosyValue]) -> Vec<Vec<f64>> {
        cells
            .iter()
            .map(|c| {
                vezero_parts_mut(&mut c.clone())
                    .into_iter()
                    .map(|x| *x)
                    .collect()
            })
            .collect()
    }

    /// Intel COSY 10.2, probes fx_runtime_vez/vez2/vez3.
    #[test]
    fn vezero_matches_cosy() {
        // A particle over the threshold in any vector is zeroed in all.
        let mut a = ves(&[
            &[1.0, 500.0, 3.0, 4.0],
            &[10.0, 20.0, 30.0, 40.0],
            &[7.0, 8.0, -900.0, 9.0],
        ]);
        rosy_vezero(&mut a, 3.0, 100.0);
        assert_eq!(
            plain(&a),
            plain(&ves(&[
                &[1.0, 0.0, 0.0, 4.0],
                &[10.0, 0.0, 0.0, 40.0],
                &[7.0, 0.0, 0.0, 9.0]
            ]))
        );
        // Only the first N vectors are looked at and changed.
        let mut a = ves(&[
            &[1.0, 500.0, 3.0, 4.0],
            &[10.0, 20.0, 30.0, 40.0],
            &[7.0, 8.0, 9.0, 9.0],
        ]);
        rosy_vezero(&mut a, 2.0, 100.0);
        assert_eq!(
            plain(&a),
            plain(&ves(&[
                &[1.0, 0.0, 3.0, 4.0],
                &[10.0, 0.0, 30.0, 40.0],
                &[7.0, 8.0, 9.0, 9.0]
            ]))
        );
        // The test is strict: |x| equal to the threshold is kept.
        let mut a = ves(&[&[1.0, 2.5], &[-2.5, 0.0]]);
        rosy_vezero(&mut a, 2.0, 2.5);
        assert_eq!(plain(&a), plain(&ves(&[&[1.0, 2.5], &[-2.5, 0.0]])));
        // A negative threshold zeroes everything.
        let mut a = ves(&[&[1.0, 2.0], &[3.0, 4.0]]);
        rosy_vezero(&mut a, 2.0, -10.0);
        assert_eq!(plain(&a), plain(&ves(&[&[0.0, 0.0], &[0.0, 0.0]])));
        // Vectors of different lengths keep their lengths.
        let mut a = ves(&[&[1.0, 2.0, 3.0], &[4.0, 5.0]]);
        rosy_vezero(&mut a, 2.0, 2.5);
        assert_eq!(plain(&a), plain(&ves(&[&[0.0, 0.0, 0.0], &[0.0, 0.0]])));
        // Elements that are arrays of real cells (an ANY array after
        // `VA(1) := 1&2&3`), the same rule.
        let arr = |xs: &[f64]| RosyValue::Arr(xs.iter().map(|&x| RosyValue::RE(x)).collect());
        let mut a = RosyValue::Arr(vec![arr(&[1.0, 2.0, 300.0]), arr(&[4.0, 5.0, 6.0])]);
        rosy_vezero(&mut a, 2.0, 100.0);
        let RosyValue::Arr(cells) = &a else {
            unreachable!()
        };
        assert_eq!(plain(cells), vec![vec![1.0, 2.0, 0.0], vec![4.0, 5.0, 0.0]]);
        // Typed array of vectors, the same rule.
        let mut t = vec![vec![1.0, 500.0], vec![2.0, 3.0]];
        rosy_vezero(&mut t, 2.0, 100.0);
        assert_eq!(t, vec![vec![1.0, 0.0], vec![2.0, 0.0]]);
    }

    /// An array of reals: each element is a vector of length 1 (particle
    /// 1), so one over the threshold zeroes the first N (Intel COSY 10.2,
    /// probe fx_runtime_vezre: 1, 500, 3 with T = 100 gives 0, 0, 0; with
    /// N = 2 and 500 third, nothing changes). The same through ANY cells.
    #[test]
    fn vezero_array_of_reals() {
        let mut a = vec![1.0, 500.0, 3.0];
        rosy_vezero_reals(&mut a, 3.0, 100.0);
        assert_eq!(a, [0.0, 0.0, 0.0]);
        let mut b = vec![1.0, 2.0, 500.0];
        rosy_vezero_reals(&mut b, 2.0, 100.0);
        assert_eq!(b, [1.0, 2.0, 500.0]);
        let mut c = vec![1.0, 100.0, 3.0];
        rosy_vezero_reals(&mut c, 3.0, 100.0);
        assert_eq!(c, [1.0, 100.0, 3.0]);
        let mut cells = vec![RosyValue::RE(1.0), RosyValue::RE(500.0), RosyValue::RE(3.0)];
        rosy_vezero(&mut cells, 3.0, 100.0);
        assert_eq!(plain(&cells), vec![vec![0.0], vec![0.0], vec![0.0]]);
        let mut cells = vec![RosyValue::RE(1.0), RosyValue::RE(2.0), RosyValue::RE(500.0)];
        rosy_vezero(&mut cells, 2.0, 100.0);
        assert_eq!(plain(&cells), vec![vec![1.0], vec![2.0], vec![500.0]]);
    }

    /// Rosy's single-vector extension (COSY: FIRST ARGUMENT IS NOT ARRAY):
    /// the first N components over T are zeroed; equal to T is kept.
    #[test]
    fn vezero_single_vector() {
        let mut v = vec![100.0, 100.5, -100.5, 300.0];
        rosy_vezero(&mut v, 3.0, 100.0);
        assert_eq!(v, [100.0, 0.0, 0.0, 300.0]);
    }

    /// A variable declared as one vector (the compiler's choice): in an ANY
    /// cell it is an array of real cells, the shape of a COSY array of
    /// reals, but it keeps the single-vector rule: the first N components
    /// over T are zeroed, equal to T kept. (vezero.rosy's dynamic variant.)
    #[test]
    fn vezero_vector_in_any_cell() {
        let arr = |xs: &[f64]| RosyValue::Arr(xs.iter().map(|&x| RosyValue::RE(x)).collect());
        let mut v = arr(&[0.001, 5.0, 0.0001, 0.01, 7.0]);
        rosy_vezero_vector(&mut v, 4.0, 0.01);
        assert_eq!(cells_of(&v), [0.001, 0.0, 0.0001, 0.01, 7.0]);
        let mut v = RosyValue::VE(vec![0.001, 5.0, 9.0]);
        rosy_vezero_vector(&mut v, 2.0, 0.01);
        assert_eq!(cells_of(&v), [0.001, 0.0, 9.0]);
        let mut r = RosyValue::RE(5.0);
        rosy_vezero_vector(&mut r, 1.0, 0.01);
        assert_eq!(r.as_f64(), 0.0);
        let mut t = vec![0.001, 5.0, 0.0001];
        rosy_vezero_vector(&mut t, 3.0, 0.01);
        assert_eq!(t, [0.001, 0.0, 0.0001]);
    }

    fn cells_of(v: &RosyValue) -> Vec<f64> {
        vezero_parts_mut(&mut v.clone())
            .into_iter()
            .map(|x| *x)
            .collect()
    }

    /// The ANY cell itself: a VE, an array of vectors, a single real (N = 0
    /// leaves it, N = 1 checks it, equal to T is kept).
    #[test]
    fn vezero_any_cell() {
        let mut v = RosyValue::VE(vec![100.0, 100.5, 7.0]);
        rosy_vezero(&mut v, 3.0, 100.0);
        assert_eq!(plain(std::slice::from_ref(&v)), vec![vec![100.0, 0.0, 7.0]]);
        let mut arr = RosyValue::Arr(ves(&[&[1.0, 500.0], &[2.0, 3.0]]));
        rosy_vezero(&mut arr, 2.0, 100.0);
        let RosyValue::Arr(cells) = &arr else {
            unreachable!()
        };
        assert_eq!(plain(cells), vec![vec![1.0, 0.0], vec![2.0, 0.0]]);
        for (n, x, want) in [
            (0.0, 500.0, 500.0),
            (1.0, 500.0, 0.0),
            (1.0, 100.0, 100.0),
            (1.0, 99.0, 99.0),
            (2.0, 500.0, 0.0),
        ] {
            let mut r = RosyValue::RE(x);
            rosy_vezero(&mut r, n, 100.0);
            assert_eq!(r.as_f64(), want, "N = {n}, x = {x}");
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
        for (i, j, k) in [(1, 1, 1), (1, 1, 2), (1, 2, 1), (2, 1, 1)] {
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
        for (i, j) in [(1, 1), (2, 1), (2, 2)] {
            let want = rosy_get(&rosy_get(&cells, i as f64, "c"), j as f64, "c");
            let got = rosy_get_ref(rosy_view(&cells, i as f64, "c"), j as f64, "c").into_owned();
            assert_eq!(want, got, "({i},{j})");
        }
    }

    fn stops(f: impl FnOnce() + std::panic::UnwindSafe) -> String {
        let err = std::panic::catch_unwind(f).expect_err("expected an out-of-bound stop");
        err.downcast_ref::<String>().cloned().unwrap_or_default()
    }

    /// Every read path stops past the end or at index 0, at each level, like
    /// COSY's `ARRAY INDEX ... OUT OF BOUND` (rosy-team/rosy#123 finding 12);
    /// it used to read a default. Indices are rounded first.
    #[test]
    fn out_of_bound_reads_stop() {
        let grid: Vec<Vec<Vec<f64>>> = vec![vec![vec![1.0, 2.0], vec![3.0]], vec![vec![4.0]]];
        for (i, j, k, bound) in [
            (3.0, 1.0, 1.0, 2),
            (1.0, 3.0, 1.0, 2),
            (1.0, 1.0, 3.0, 2),
            (0.4, 1.0, 1.0, 2),
            (2.5, 1.0, 1.0, 2),
        ] {
            let g = grid.clone();
            let m = stops(move || {
                rosy_get(&rosy_get(&rosy_get(&g, i, "g"), j, "g"), k, "g");
            });
            assert!(
                m.contains("OUT OF BOUND") && m.contains(&format!("bound {bound}")),
                "{m}"
            );
            let g = grid.clone();
            let m = stops(move || {
                rosy_get(rosy_view(rosy_view(&g, i, "g"), j, "g"), k, "g");
            });
            assert!(m.contains("OUT OF BOUND"), "{m}");
            let g = grid.clone();
            let m = stops(move || {
                let _ = rosy_get_ref(rosy_view(rosy_view(&g, i, "g"), j, "g"), k, "g");
            });
            assert!(m.contains("OUT OF BOUND"), "{m}");
        }
        let m = stops(|| {
            rosy_get(&5.0_f64, 2.0, "r");
        });
        assert!(m.contains("index 2 of 'r', bound 1"), "{m}");
        let m = stops(|| {
            rosy_get(&RosyValue::RE(1.0), 2.0, "c");
        });
        assert!(m.contains("index 2 of 'c', bound 1"), "{m}");
        let m = stops(|| {
            rosy_get(&RosyValue::VE(vec![5.0, 6.0]), 3.0, "c");
        });
        assert!(m.contains("index 3 of 'c', bound 2"), "{m}");
    }

    /// Writes: past the end of a sized array stops; an empty (unsized) array
    /// grows; index 0 stops.
    #[test]
    fn out_of_bound_writes() {
        let m = stops(|| {
            let mut a = vec![1.0, 2.0, 3.0];
            *rosy_get_mut(&mut a, 4.0, "a") = 7.0;
        });
        assert!(m.contains("index 4 of 'a', bound 3"), "{m}");
        let m = stops(|| {
            let mut a = RosyValue::Arr(vec![RosyValue::RE(1.0); 3]);
            *rosy_get_mut(&mut a, 3.5, "a") = RosyValue::RE(7.0);
        });
        assert!(m.contains("index 4 of 'a', bound 3"), "{m}");
        let m = stops(|| {
            let mut v = RosyValue::VE(vec![1.0, 2.0, 3.0]);
            *rosy_get_mut(&mut v, 4.0, "v") = RosyValue::RE(7.0);
        });
        assert!(m.contains("index 4 of 'v', bound 3"), "{m}");
        let m = stops(|| {
            let mut a = vec![1.0];
            *rosy_get_mut(&mut a, 0.0, "a") = 7.0;
        });
        assert!(m.contains("Index 0"), "{m}");
        let mut a = vec![1.0, 2.0, 3.0];
        *rosy_get_mut(&mut a, 3.49, "a") = 9.0;
        assert_eq!(a, [1.0, 2.0, 9.0]);
        let mut empty: Vec<f64> = Vec::new();
        *rosy_get_mut(&mut empty, 3.0, "x") = 3.0;
        assert_eq!(empty, [0.0, 0.0, 3.0]);
        let mut cells = RosyValue::Arr(Vec::new());
        *rosy_get_mut(&mut cells, 2.0, "x") = RosyValue::RE(2.0);
        assert!(matches!(&cells, RosyValue::Arr(v) if v.len() == 2));
        // A sized ANY cell indexed past 1 stops.
        let m = stops(|| {
            let mut r = RosyValue::RE(5.0);
            *rosy_get_mut(&mut r, 2.0, "r") = RosyValue::RE(7.0);
        });
        assert!(m.contains("index 2 of 'r', bound 1"), "{m}");
        // An unsized array keeps growing, one element at a time or not.
        let mut grown: Vec<f64> = Vec::new();
        *rosy_get_mut_grow(&mut grown, 1.0, "x") = 1.0;
        *rosy_get_mut_grow(&mut grown, 2.0, "x") = 2.0;
        *rosy_get_mut_grow(&mut grown, 4.0, "x") = 4.0;
        assert_eq!(grown, [1.0, 2.0, 0.0, 4.0]);
        let mut cell = RosyValue::RE(1.0);
        *rosy_get_mut_grow(&mut cell, 3.0, "x") = RosyValue::RE(3.0);
        assert!(matches!(&cell, RosyValue::Arr(v) if v.len() == 3));
    }

    fn cells(v: &RosyValue) -> Vec<f64> {
        match v {
            RosyValue::Arr(c) => c.iter().map(|x| x.as_f64()).collect(),
            RosyValue::VE(xs) => xs.clone(),
            other => vec![other.as_f64()],
        }
    }

    /// A vector in an ANY cell: the last element and the first can be
    /// written without growing; past the end stops unless growing is
    /// allowed; an empty one grows.
    #[test]
    fn writes_into_a_vector_cell() {
        let mut v = RosyValue::VE(vec![1.0, 2.0, 3.0]);
        *rosy_get_mut(&mut v, 3.0, "v") = RosyValue::RE(9.0);
        *rosy_get_mut(&mut v, 1.0, "v") = RosyValue::RE(8.0);
        assert_eq!(cells(&v), [8.0, 2.0, 9.0]);
        let mut v = RosyValue::VE(vec![1.0, 2.0, 3.0]);
        *rosy_get_mut_grow(&mut v, 5.0, "v") = RosyValue::RE(5.0);
        assert_eq!(cells(&v), [1.0, 2.0, 3.0, 0.0, 5.0]);
        let mut v = RosyValue::VE(Vec::new());
        *rosy_get_mut(&mut v, 2.0, "v") = RosyValue::RE(2.0);
        assert_eq!(cells(&v), [0.0, 2.0]);
        let m = stops(|| {
            let mut v = RosyValue::VE(vec![1.0, 2.0, 3.0]);
            *rosy_get_mut(&mut v, 4.0, "v") = RosyValue::RE(4.0);
        });
        assert!(m.contains("index 4 of 'v', bound 3"), "{m}");
    }

    /// Through a reference to the container (`&mut &mut Vec`, `&mut &mut
    /// RosyValue`): the write lands in the caller's container.
    #[test]
    fn writes_through_a_reference() {
        let mut a = vec![1.0, 2.0, 3.0];
        {
            let mut r: &mut Vec<f64> = &mut a;
            *rosy_get_mut(&mut r, 2.0, "a") = 7.0;
            *rosy_get_mut_grow(&mut r, 4.0, "a") = 4.0;
        }
        assert_eq!(a, [1.0, 7.0, 3.0, 4.0]);
        let mut c = RosyValue::Arr(vec![RosyValue::RE(1.0); 2]);
        {
            let mut r: &mut RosyValue = &mut c;
            *rosy_get_mut(&mut r, 2.0, "c") = RosyValue::RE(7.0);
        }
        assert_eq!(cells(&c), [1.0, 7.0]);
        let m = stops(|| {
            let mut a = vec![1.0, 2.0, 3.0];
            let mut r: &mut Vec<f64> = &mut a;
            *rosy_get_mut(&mut r, 4.0, "a") = 7.0;
        });
        assert!(m.contains("index 4 of 'a', bound 3"), "{m}");
    }
}

#[cfg(test)]
mod text_index_tests {
    use super::*;
    use crate::operators::extract::RosyExtract;

    /// Intel COSY 10.2, probes fx_runtime_idx, fx_runtime_sub2, fx_runtime_e1/e2
    /// (rosy-team/rosy#123 finding 13).
    #[test]
    fn substr_like_cosy() {
        let s = "ABCDEF";
        for (a, b, want) in [
            (2.5, 4.49, "CD"),
            (2.6, 4.4, "CD"),
            (4.0, 6.0, "DEF"),
            (4.0, 7.0, "DEF"),
            (1.0, 1.0, "A"),
            (6.0, 6.0, "F"),
            (6.0, 1.0, "ABCDEF"),
            (4.0, 2.0, "BCD"),
            (9.0, 4.0, "DEF"),
            (2.0, 0.0, "AB"),
            (0.0, 0.0, ""),
            (0.5, 2.0, "AB"),
            (-2.0, 3.0, "ABC"),
            (7.0, 9.0, ""),
            (8.0, 7.0, ""),
            (6.5, 9.0, ""),
            (5.5, 6.5, "F"),
        ] {
            assert_eq!(rosy_substr(s, a, b), want, "SUBSTR {a} {b}");
        }
        assert_eq!(rosy_substr("", 1.0, 3.0), "");
        // Bytes, like COSY: 'aéb' is 4 bytes.
        assert_eq!(rosy_substr("aéb", 2.0, 9.0), "éb");
        assert_eq!(rosy_substr("éab", 3.0, 4.0), "ab");
    }

    /// VELGET rounds and stops outside 1..=len (findings 12, 13).
    #[test]
    fn velget_rounds_and_checks() {
        let v = vec![1.0, 9.0, 3.0];
        assert_eq!(rosy_velget(&v, 2.5).unwrap(), 3.0);
        assert_eq!(rosy_velget(&v, 2.49).unwrap(), 9.0);
        assert_eq!(rosy_velget(&v, 0.5).unwrap(), 1.0);
        assert_eq!(rosy_velget(&v, 3.49).unwrap(), 3.0);
        for i in [0.4, 3.5, 4.0, -1.0] {
            let e = rosy_velget(&v, i).unwrap_err().to_string();
            assert!(e.contains("VELGET: index is out of bound"), "{i}: {e}");
        }
    }

    /// `|` on strings counts bytes like COSY (probe fx_runtime_utf8, finding
    /// 55), and on reals and complex numbers rounds (findings 4, 13).
    #[test]
    fn extract_bytes_and_rounding() {
        let s = String::from("éab");
        assert_eq!((&s).rosy_extract(&4.0).unwrap(), "b");
        assert_eq!((&s).rosy_extract(&3.0).unwrap(), "a");
        assert_eq!((&s).rosy_extract(&vec![3.0, 4.0]).unwrap(), "ab");
        assert_eq!((&s).rosy_extract(&vec![1.0, 2.0]).unwrap(), "é");
        assert_eq!((&s).rosy_extract(&vec![1.0, 3.0]).unwrap(), "éa");
        // Half a character can't be a Rust string.
        assert_eq!((&s).rosy_extract(&1.0).unwrap(), "\u{FFFD}");
        assert!((&s).rosy_extract(&5.0).is_err());
        let r = 5.0_f64;
        assert_eq!((&r).rosy_extract(&1.49).unwrap(), 5.0);
        assert_eq!((&r).rosy_extract(&0.5).unwrap(), 5.0);
        assert!((&r).rosy_extract(&1.5).is_err());
        assert!((&r).rosy_extract(&0.0).is_err());
        let c = CM::new(3.0, 4.0);
        assert_eq!((&c).rosy_extract(&1.49).unwrap(), 3.0);
        assert_eq!((&c).rosy_extract(&1.5).unwrap(), 4.0);
        assert_eq!((&c).rosy_extract(&0.5).unwrap(), 3.0);
        assert_eq!((&c).rosy_extract(&2.49).unwrap(), 4.0);
        assert!((&c).rosy_extract(&2.5).is_err());
    }
}

#[cfg(test)]
mod parse_real_tests {
    use super::*;

    /// Intel COSY 10.2, probes fx_runtime_stcre/stcre2/stcre_case (finding 15).
    #[test]
    fn parse_real_like_cosy() {
        for (t, want) in [
            ("1D2", 100.0),
            ("1d2", 100.0),
            ("-1.5D-1", -0.15),
            (" 2.5E1 ", 25.0),
            (".5", 0.5),
            ("-.5D1", -5.0),
            ("+3", 3.0),
            ("1d-2", 0.01),
        ] {
            assert_eq!(rosy_parse_real(t), Some(want), "{t:?}");
        }
        // Exponent signs and both letters; a bare 'D3' is no number.
        for (t, want) in [
            ("1d-3", 0.001),
            ("1D+3", 1000.0),
            ("-1D3", -1000.0),
            ("2.5d+1", 25.0),
        ] {
            assert_eq!(rosy_parse_real(t), Some(want), "{t:?}");
        }
        assert_eq!(rosy_parse_real("D3"), None);
        assert_eq!(rosy_parse_real("1D"), None);
        assert_eq!(rosy_parse_real("ABC"), None);
        assert_eq!(rosy_parse_real(""), None);
        assert_eq!(rosy_parse_real("INF"), Some(f64::INFINITY));
        assert!(rosy_parse_real("NAN").unwrap().is_nan());
        assert_eq!(String::from("1D2").as_f64_val(), 100.0);
        assert_eq!(String::from("ABC").as_f64_val(), 0.0);
        use crate::intrinsics::re_convert::RosyREConvert;
        assert_eq!(String::from("1D3").rosy_re_convert().unwrap(), 1000.0);
        assert_eq!(String::from("ABC").rosy_re_convert().unwrap(), 0.0);
        assert_eq!(RosyValue::ST("-.5d1".into()).as_f64(), -5.0);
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
