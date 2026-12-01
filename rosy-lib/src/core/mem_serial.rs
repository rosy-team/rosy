//! Memory serialization runtime support for Rosy.
//!
//! Implements WRITEM/READM semantics: serialize a Rosy variable into parallel
//! arrays (double-precision part, integer metadata part, DA parameters) and
//! deserialize back again.
//!
//! ## Rosy serialization format
//!
//! WRITEM fills four outputs, laid out as Intel COSY 10.2 does
//! (rosy-team/rosy#123 finding 23):
//!
//! - `var_info` (a VE) — `[type_code, n, 201309]`
//! - `dp_array` (an array) — elements 1..n: the numbers (RE: the value, CM:
//!   re and im, VE: the elements, DA: the coefficients, CD: re and im of
//!   each coefficient, ST and LO: zeros); later elements untouched
//! - `int_array` (an array) — elements 1..n: ST character codes, LO 1/0,
//!   DA the COSY monomial number of each coefficient, CD the number
//!   followed by 0, zeros otherwise
//! - `da_params` — RE 0 for every type but DA/CD, which give the DAINI
//!   setup `[order, nv]` (then the DANOTW weights, if any is not 1)
//!
//! A DA stores its nonzero terms by increasing monomial number in COSY's
//! numbering (`taylor::cosy_numbering`), not in Rosy's storage order, so
//! READM reads arrays COSY's WRITEM filled.
//!
//! Type codes (mirroring COSY conventions):
//! - 1 = RE (f64)
//! - 2 = ST (String)
//! - 3 = LO (bool)
//! - 4 = CM (Complex64)
//! - 5 = VE (Vec\<f64\>)
//! - 8 = DA
//! - 9 = CD
//!
//! These equal `TYPE` of the same value.
//!
//! The version word is COSY's, 201309 (Rosy before this wrote 1).

use anyhow::{Result, bail};

/// Version identifier embedded in WRITEM output.
pub const WRITEM_VERSION: f64 = 201309.0;

// ──────────────────────────────────────────────────────────────────────────────
// Trait definitions
// ──────────────────────────────────────────────────────────────────────────────

/// Serialize a Rosy variable to the WRITEM array representation.
///
/// Returns `(var_info, dp_array, int_array, da_params)`; `dp_array` and
/// `int_array` have n entries each except for DA/CD, and `da_params` is
/// empty for every type but DA/CD (WRITEM then stores RE 0).
pub trait RosyWritem {
    fn writem(&self) -> (Vec<f64>, Vec<f64>, Vec<f64>, Vec<f64>);
}

/// Deserialize a Rosy variable from the WRITEM array representation.
pub trait RosyReadm: Sized {
    /// Expected type code for this type (used for validation).
    fn expected_type_code() -> f64;
    /// COSY rounds the stored code (NINT): 8.4 is a DA, 8.5 a CD.
    fn accepts_type_code(code: f64) -> bool {
        code.round() == Self::expected_type_code()
    }

    fn readm(
        var_info: &[f64],
        length: f64,
        dp_array: &[f64],
        int_array: &[f64],
        da_params: &[f64],
    ) -> Result<Self>;
}

/// COSY's READM checks of VI and of its length argument: VI holds at least
/// (type, n, version), the version is 201309, and the length is at least n
/// (COSY: "2ND ARGUMENT (VE) TOO SHORT", "THE VERSION ID ... INCOMPATIBLE",
/// "ARRAY LENGTH (3RD ARGUMENT) TOO SHORT"). Returns n, the number of
/// cells, rounded as COSY's NINT rounds it (2.6 reads 3 cells); a negative
/// n reads none, as in COSY.
fn read_header(var_info: &[f64], length: f64) -> Result<usize> {
    if var_info.len() < 3 {
        bail!(
            "READM: the 2nd argument (VE) is too short: {} element(s), (type, length, version) needed",
            var_info.len()
        );
    }
    if var_info[2].round() != WRITEM_VERSION {
        bail!(
            "READM: the version ID {} is incompatible, WRITEM writes {WRITEM_VERSION}",
            var_info[2]
        );
    }
    // A negative n reads no cells: `as usize` below saturates it to 0.
    let n = var_info[1].round();
    if length.round() < n {
        bail!("READM: array length (3rd argument) {length} too short for {n} cells");
    }
    Ok(n as usize)
}

// ──────────────────────────────────────────────────────────────────────────────
// RE (f64)
// ──────────────────────────────────────────────────────────────────────────────

impl RosyWritem for f64 {
    fn writem(&self) -> (Vec<f64>, Vec<f64>, Vec<f64>, Vec<f64>) {
        let dp = vec![*self];
        let int = vec![0.0];
        let da_params = vec![];
        let var_info = vec![1.0, dp.len() as f64, WRITEM_VERSION];
        (var_info, dp, int, da_params)
    }
}

impl RosyReadm for f64 {
    fn expected_type_code() -> f64 {
        1.0
    }

    fn readm(
        var_info: &[f64],
        length: f64,
        dp_array: &[f64],
        _int_array: &[f64],
        _da_params: &[f64],
    ) -> Result<Self> {
        read_header(var_info, length)?;
        let type_code = var_info[0];
        if !Self::accepts_type_code(type_code) {
            bail!(
                "READM: type code mismatch — buffer contains type {type_code} but expected {} (RE)",
                Self::expected_type_code()
            );
        }
        if dp_array.is_empty() {
            bail!("READM: dp_array is empty for RE type");
        }
        Ok(dp_array[0])
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// ST (String)
// ──────────────────────────────────────────────────────────────────────────────

impl RosyWritem for String {
    fn writem(&self) -> (Vec<f64>, Vec<f64>, Vec<f64>, Vec<f64>) {
        // Encode each byte of the string as one f64 in int_array.
        let int: Vec<f64> = self.as_bytes().iter().map(|&b| b as f64).collect();
        let dp = vec![0.0; int.len()];
        let da_params = vec![];
        let var_info = vec![2.0, int.len() as f64, WRITEM_VERSION];
        (var_info, dp, int, da_params)
    }
}

impl RosyReadm for String {
    fn expected_type_code() -> f64 {
        2.0
    }

    fn readm(
        var_info: &[f64],
        length: f64,
        _dp_array: &[f64],
        int_array: &[f64],
        _da_params: &[f64],
    ) -> Result<Self> {
        let n = read_header(var_info, length)?;
        let type_code = var_info[0];
        if !Self::accepts_type_code(type_code) {
            bail!(
                "READM: type code mismatch — buffer contains type {type_code} but expected {} (ST)",
                Self::expected_type_code()
            );
        }
        if int_array.len() < n {
            bail!(
                "READM: int_array has {} elements but ST length is {n}",
                int_array.len()
            );
        }
        let bytes: Vec<u8> = int_array[..n].iter().map(|&v| v as u8).collect();
        String::from_utf8(bytes)
            .map_err(|e| anyhow::anyhow!("READM: invalid UTF-8 in ST reconstruction: {}", e))
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// LO (bool)
// ──────────────────────────────────────────────────────────────────────────────

impl RosyWritem for bool {
    fn writem(&self) -> (Vec<f64>, Vec<f64>, Vec<f64>, Vec<f64>) {
        let int = vec![if *self { 1.0 } else { 0.0 }];
        let dp = vec![0.0];
        let da_params = vec![];
        let var_info = vec![3.0, int.len() as f64, WRITEM_VERSION];
        (var_info, dp, int, da_params)
    }
}

impl RosyReadm for bool {
    fn expected_type_code() -> f64 {
        3.0
    }

    fn readm(
        var_info: &[f64],
        length: f64,
        _dp_array: &[f64],
        int_array: &[f64],
        _da_params: &[f64],
    ) -> Result<Self> {
        read_header(var_info, length)?;
        let type_code = var_info[0];
        if !Self::accepts_type_code(type_code) {
            bail!(
                "READM: type code mismatch — buffer contains type {type_code} but expected {} (LO)",
                Self::expected_type_code()
            );
        }
        if int_array.is_empty() {
            bail!("READM: int_array is empty for LO type");
        }
        Ok(int_array[0] != 0.0)
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// CM (Complex64)
// ──────────────────────────────────────────────────────────────────────────────

impl RosyWritem for num_complex::Complex64 {
    fn writem(&self) -> (Vec<f64>, Vec<f64>, Vec<f64>, Vec<f64>) {
        let dp = vec![self.re, self.im];
        let int = vec![0.0; 2];
        let da_params = vec![];
        let var_info = vec![4.0, dp.len() as f64, WRITEM_VERSION];
        (var_info, dp, int, da_params)
    }
}

impl RosyReadm for num_complex::Complex64 {
    fn expected_type_code() -> f64 {
        4.0
    }

    fn readm(
        var_info: &[f64],
        length: f64,
        dp_array: &[f64],
        _int_array: &[f64],
        _da_params: &[f64],
    ) -> Result<Self> {
        read_header(var_info, length)?;
        let type_code = var_info[0];
        if !Self::accepts_type_code(type_code) {
            bail!(
                "READM: type code mismatch — buffer contains type {type_code} but expected {} (CM)",
                Self::expected_type_code()
            );
        }
        if dp_array.len() < 2 {
            bail!("READM: dp_array has fewer than 2 elements for CM type");
        }
        Ok(num_complex::Complex64::new(dp_array[0], dp_array[1]))
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// VE (Vec<f64>)
// ──────────────────────────────────────────────────────────────────────────────

impl RosyWritem for Vec<f64> {
    fn writem(&self) -> (Vec<f64>, Vec<f64>, Vec<f64>, Vec<f64>) {
        let dp = self.clone();
        let int = vec![0.0; dp.len()];
        let da_params = vec![];
        let var_info = vec![5.0, dp.len() as f64, WRITEM_VERSION];
        (var_info, dp, int, da_params)
    }
}

impl RosyReadm for Vec<f64> {
    fn expected_type_code() -> f64 {
        5.0
    }

    fn readm(
        var_info: &[f64],
        length: f64,
        dp_array: &[f64],
        _int_array: &[f64],
        _da_params: &[f64],
    ) -> Result<Self> {
        let n = read_header(var_info, length)?;
        let type_code = var_info[0];
        if !Self::accepts_type_code(type_code) {
            bail!(
                "READM: type code mismatch — buffer contains type {type_code} but expected {} (VE)",
                Self::expected_type_code()
            );
        }
        if dp_array.len() < n {
            bail!(
                "READM: dp_array has {} elements but VE length is {}",
                dp_array.len(),
                n
            );
        }
        Ok(dp_array[..n].to_vec())
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// DA and CD, laid out as COSY lays them out in its memory (WRITEM copies
// a variable's memory cells: CC into dp_array, NC into int_array):
//   DA: one cell per nonzero term, by increasing COSY monomial number:
//       dp = coefficient, int = monomial number
//   CD: two cells per nonzero term: (real part, number), (imaginary part, 0)
//   var_info[1] = number of cells; da_params = DAINI order, number of
//   variables, and the weights if DANOTW set any (see
//   `taylor::cosy_numbering`, which also gives the numbering)
// Measured with Intel COSY 10.2 (rosy-team/rosy#123 finding 23).
// ──────────────────────────────────────────────────────────────────────────────

/// The nonzero terms of a DA/CD as (COSY number, coefficient), by
/// increasing number, and the DA setup WRITEM stores.
fn cosy_terms<T: crate::taylor::DACoefficient>(
    da: &crate::taylor::da::DA<T>,
) -> (Vec<(u32, T)>, Vec<f64>) {
    use crate::taylor::cosy_numbering::{cosy_numbering, da_setup};
    let rt = crate::taylor::get_runtime().expect("Taylor system not initialized");
    let numbering = cosy_numbering(&rt).expect("WRITEM: COSY numbering of this DAINI setup");
    let mut terms: Vec<(u32, T)> = da
        .nonzero
        .iter()
        .map(|&i| (numbering.cosy_number[i as usize], da.coeffs[i as usize]))
        .filter(|(_, c)| c.abs() != 0.0)
        .collect();
    terms.sort_by_key(|&(k, _)| k);
    (terms, da_setup(&rt))
}

/// Builds a DA/CD from (COSY number, coefficient) pairs after checking the
/// DA setup `da_params` against DAINI's (COSY's DACHK). Every term is
/// kept, whatever DANOT and DAEPS are, as COSY copies the cells.
fn from_cosy_terms<T: crate::taylor::DACoefficient>(
    da_params: &[f64],
    terms: impl Iterator<Item = (f64, T)>,
) -> Result<crate::taylor::da::DA<T>> {
    use crate::taylor::cosy_numbering::{check_da_setup, cosy_numbering};
    let rt = crate::taylor::get_runtime()
        .map_err(|e| anyhow::anyhow!("READM: Taylor system not initialized: {e}"))?;
    check_da_setup(&rt, da_params, "READM")?;
    let numbering = cosy_numbering(&rt)?;
    drop(rt);
    let n = numbering.rosy_index.len();
    let mut cells = Vec::new();
    for (k, c) in terms {
        if k.fract() != 0.0 || !(1.0..=n as f64).contains(&k) {
            bail!("READM: monomial number {k} is not one of this DAINI setup's 1..{n}");
        }
        cells.push((numbering.rosy_index[k as usize - 1], c));
    }
    // COSY's READM copies the cells as they are: a term above the
    // momentary DANOT order or below DAEPS stays in the DA.
    Ok(crate::taylor::da::DA::from_cells(cells))
}

/// dp_array and int_array must hold the n cells READM reads.
fn cell_room(n: usize, dp_array: &[f64], int_array: &[f64]) -> Result<()> {
    if dp_array.len() < n || int_array.len() < n {
        bail!(
            "READM: the arrays have {} and {} elements but {n} are needed",
            dp_array.len(),
            int_array.len()
        );
    }
    Ok(())
}

impl RosyWritem for crate::taylor::DA {
    fn writem(&self) -> (Vec<f64>, Vec<f64>, Vec<f64>, Vec<f64>) {
        let (terms, da_params) = cosy_terms(self);
        let dp: Vec<f64> = terms.iter().map(|&(_, c)| c).collect();
        let int: Vec<f64> = terms.iter().map(|&(k, _)| k as f64).collect();
        let var_info = vec![8.0, dp.len() as f64, WRITEM_VERSION];
        (var_info, dp, int, da_params)
    }
}

impl RosyReadm for crate::taylor::DA {
    fn expected_type_code() -> f64 {
        8.0
    }

    fn readm(
        var_info: &[f64],
        length: f64,
        dp_array: &[f64],
        int_array: &[f64],
        da_params: &[f64],
    ) -> Result<Self> {
        let n = read_header(var_info, length)?;
        let type_code = var_info[0];
        if !Self::accepts_type_code(type_code) {
            bail!(
                "READM: type code mismatch — buffer contains type {type_code} but expected {} (DA)",
                Self::expected_type_code()
            );
        }
        cell_room(n, dp_array, int_array)?;
        from_cosy_terms(da_params, (0..n).map(|i| (int_array[i], dp_array[i])))
    }
}

impl RosyWritem for crate::taylor::CD {
    fn writem(&self) -> (Vec<f64>, Vec<f64>, Vec<f64>, Vec<f64>) {
        let (terms, da_params) = cosy_terms(self);
        let mut dp = Vec::with_capacity(2 * terms.len());
        let mut int = Vec::with_capacity(2 * terms.len());
        for (k, c) in terms {
            dp.extend([c.re, c.im]);
            int.extend([k as f64, 0.0]);
        }
        let var_info = vec![9.0, dp.len() as f64, WRITEM_VERSION];
        (var_info, dp, int, da_params)
    }
}

impl RosyReadm for crate::taylor::CD {
    fn expected_type_code() -> f64 {
        9.0
    }

    fn readm(
        var_info: &[f64],
        length: f64,
        dp_array: &[f64],
        int_array: &[f64],
        da_params: &[f64],
    ) -> Result<Self> {
        let n = read_header(var_info, length)?;
        let type_code = var_info[0];
        if !Self::accepts_type_code(type_code) {
            bail!(
                "READM: type code mismatch — buffer contains type {type_code} but expected {} (CD)",
                Self::expected_type_code()
            );
        }
        cell_room(n, dp_array, int_array)?;
        if n % 2 != 0 {
            bail!("READM: a CD takes two cells per term, but the length is {n}");
        }
        from_cosy_terms(
            da_params,
            (0..n / 2).map(|t| {
                let c = num_complex::Complex64::new(dp_array[2 * t], dp_array[2 * t + 1]);
                (int_array[2 * t], c)
            }),
        )
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// ANY (RosyValue): dispatch on the value / on the stored type code
// ──────────────────────────────────────────────────────────────────────────────

impl RosyWritem for crate::RosyValue {
    fn writem(&self) -> (Vec<f64>, Vec<f64>, Vec<f64>, Vec<f64>) {
        use crate::RosyValue as V;
        match self {
            V::RE(x) => x.writem(),
            V::ST(x) => x.writem(),
            V::LO(x) => x.writem(),
            V::CM(x) => x.writem(),
            V::VE(x) => x.writem(),
            V::DA(x) => x.writem(),
            V::CD(x) => x.writem(),
            // An ANY cell can hold a vector as a list of RE values.
            V::Arr(a) if a.iter().all(|v| matches!(v, V::RE(_))) => {
                a.iter().map(|v| v.as_f64()).collect::<Vec<f64>>().writem()
            }
            V::Arr(_) => panic!("WRITEM: the first argument must be one variable, not an array"),
        }
    }
}

impl RosyReadm for crate::RosyValue {
    /// Not used: `readm` below picks the type from the stored code and
    /// never checks it against an expected one.
    fn expected_type_code() -> f64 {
        0.0
    }

    fn readm(
        var_info: &[f64],
        length: f64,
        dp_array: &[f64],
        int_array: &[f64],
        da_params: &[f64],
    ) -> Result<Self> {
        use crate::RosyValue as V;
        let Some(&code) = var_info.first() else {
            bail!("READM: var_info is empty");
        };
        let args = (var_info, length, dp_array, int_array, da_params);
        Ok(match code.round() as i64 {
            1 => V::RE(f64::readm(args.0, args.1, args.2, args.3, args.4)?),
            2 => V::ST(String::readm(args.0, args.1, args.2, args.3, args.4)?),
            3 => V::LO(bool::readm(args.0, args.1, args.2, args.3, args.4)?),
            4 => V::CM(num_complex::Complex64::readm(
                args.0, args.1, args.2, args.3, args.4,
            )?),
            5 => V::VE(Vec::<f64>::readm(args.0, args.1, args.2, args.3, args.4)?),
            8 => V::DA(crate::taylor::DA::readm(
                args.0, args.1, args.2, args.3, args.4,
            )?),
            9 => V::CD(crate::taylor::CD::readm(
                args.0, args.1, args.2, args.3, args.4,
            )?),
            _ => bail!("READM: unknown type code {code}"),
        })
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// Where WRITEM stores and READM reads: COSY's argument shapes
// ──────────────────────────────────────────────────────────────────────────────

/// A variable that receives a whole value (WRITEM's VI and DPAR).
pub trait WritemCell {
    /// Store a vector (VI, or DPAR of a DA).
    fn put_vec(&mut self, v: Vec<f64>) -> Result<()>;
    /// Store RE 0 (DPAR of every type but DA/CD).
    fn put_zero(&mut self) -> Result<()>;
}

impl WritemCell for Vec<f64> {
    fn put_vec(&mut self, v: Vec<f64>) -> Result<()> {
        *self = v;
        Ok(())
    }
    fn put_zero(&mut self) -> Result<()> {
        // A VE variable cannot hold RE 0; a one-element vector is closest.
        *self = vec![0.0];
        Ok(())
    }
}

impl WritemCell for f64 {
    fn put_vec(&mut self, v: Vec<f64>) -> Result<()> {
        bail!(
            "WRITEM: a RE variable cannot hold the {} numbers WRITEM stores here",
            v.len()
        )
    }
    fn put_zero(&mut self) -> Result<()> {
        *self = 0.0;
        Ok(())
    }
}

impl WritemCell for crate::RosyValue {
    fn put_vec(&mut self, v: Vec<f64>) -> Result<()> {
        *self = crate::RosyValue::VE(v);
        Ok(())
    }
    fn put_zero(&mut self) -> Result<()> {
        *self = crate::RosyValue::RE(0.0);
        Ok(())
    }
}

/// An array whose first elements WRITEM sets (DP and IN); the rest stay.
pub trait WritemArray {
    fn put_elems(&mut self, v: &[f64]) -> Result<()>;
}

fn check_room(have: usize, need: usize) -> Result<()> {
    if have < need {
        // COSY: "ERROR IN WRITEM, VARIABLE EXHAUSTED".
        bail!("WRITEM: the array has {have} elements but {need} are needed");
    }
    Ok(())
}

impl WritemArray for Vec<f64> {
    fn put_elems(&mut self, v: &[f64]) -> Result<()> {
        check_room(self.len(), v.len())?;
        self[..v.len()].copy_from_slice(v);
        Ok(())
    }
}

impl WritemArray for Vec<crate::RosyValue> {
    fn put_elems(&mut self, v: &[f64]) -> Result<()> {
        check_room(self.len(), v.len())?;
        for (slot, x) in self.iter_mut().zip(v) {
            *slot = crate::RosyValue::RE(*x);
        }
        Ok(())
    }
}

impl WritemArray for crate::RosyValue {
    fn put_elems(&mut self, v: &[f64]) -> Result<()> {
        match self {
            crate::RosyValue::Arr(a) => a.put_elems(v),
            crate::RosyValue::VE(a) => a.put_elems(v),
            other => bail!(
                "WRITEM: expected an array, found a {} variable",
                other.kind_name()
            ),
        }
    }
}

/// READM's inputs (VI, DP, IN, DPAR) as numbers.
pub trait WritemSource {
    fn to_f64s(&self) -> Vec<f64>;
}

impl WritemSource for f64 {
    fn to_f64s(&self) -> Vec<f64> {
        vec![*self]
    }
}

impl WritemSource for Vec<f64> {
    fn to_f64s(&self) -> Vec<f64> {
        self.clone()
    }
}

impl WritemSource for Vec<crate::RosyValue> {
    fn to_f64s(&self) -> Vec<f64> {
        self.iter().map(|v| v.as_f64()).collect()
    }
}

impl WritemSource for crate::RosyValue {
    fn to_f64s(&self) -> Vec<f64> {
        match self {
            crate::RosyValue::VE(v) => v.clone(),
            crate::RosyValue::Arr(a) => a.to_f64s(),
            other => vec![other.as_f64()],
        }
    }
}

/// `WRITEM x vi n dp in dpar`.
pub fn writem_store(
    x: &impl RosyWritem,
    var_info: &mut impl WritemCell,
    dp_array: &mut impl WritemArray,
    int_array: &mut impl WritemArray,
    da_params: &mut impl WritemCell,
) -> Result<()> {
    let (vi, dp, int, dpar) = x.writem();
    dp_array.put_elems(&dp)?;
    int_array.put_elems(&int)?;
    var_info.put_vec(vi)?;
    if dpar.is_empty() {
        da_params.put_zero()
    } else {
        da_params.put_vec(dpar)
    }
}

/// `READM y vi n dp in dpar`.
pub fn readm_load<T: RosyReadm>(
    out: &mut T,
    var_info: &impl WritemSource,
    length: f64,
    dp_array: &impl WritemSource,
    int_array: &impl WritemSource,
    da_params: &impl WritemSource,
) -> Result<()> {
    *out = T::readm(
        &var_info.to_f64s(),
        length,
        &dp_array.to_f64s(),
        &int_array.to_f64s(),
        &da_params.to_f64s(),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RosyValue;

    fn store(x: &impl RosyWritem) -> (Vec<f64>, Vec<f64>, Vec<f64>, RosyValue) {
        let mut vi = vec![0.0];
        let mut dp = vec![-7.0; 6];
        let mut int = vec![-7.0; 6];
        let mut dpar = RosyValue::RE(-7.0);
        writem_store(x, &mut vi, &mut dp, &mut int, &mut dpar).unwrap();
        (vi, dp, int, dpar)
    }

    // Expected values: Intel COSY 10.2 (WRITEM into VI 10, DP 1 20, IN 1 20,
    // DPAR 10, with DP/IN prefilled with -7 and DPAR := -7).
    #[test]
    fn layouts_match_cosy() {
        let (vi, dp, int, dpar) = store(&2.5);
        assert_eq!(vi, [1.0, 1.0, 201309.0]);
        assert_eq!(dp[..2], [2.5, -7.0]);
        assert_eq!(int[..2], [0.0, -7.0]);
        assert!(matches!(dpar, RosyValue::RE(x) if x == 0.0));

        let (vi, dp, int, _) = store(&vec![1.5, 2.5, 3.5]);
        assert_eq!(vi, [5.0, 3.0, 201309.0]);
        assert_eq!(dp[..4], [1.5, 2.5, 3.5, -7.0]);
        assert_eq!(int[..4], [0.0, 0.0, 0.0, -7.0]);

        let (vi, dp, int, _) = store(&"HELLO".to_string());
        assert_eq!(vi, [2.0, 5.0, 201309.0]);
        assert_eq!(int[..6], [72.0, 69.0, 76.0, 76.0, 79.0, -7.0]);
        assert_eq!(dp[..6], [0.0, 0.0, 0.0, 0.0, 0.0, -7.0]);

        for (b, code) in [(true, 1.0), (false, 0.0)] {
            let (vi, dp, int, _) = store(&b);
            assert_eq!(vi, [3.0, 1.0, 201309.0]);
            assert_eq!(dp[..2], [0.0, -7.0]);
            assert_eq!(int[..2], [code, -7.0]);
        }

        let (vi, dp, int, _) = store(&num_complex::Complex64::new(1.5, -2.0));
        assert_eq!(vi, [4.0, 2.0, 201309.0]);
        assert_eq!(dp[..3], [1.5, -2.0, -7.0]);
        assert_eq!(int[..3], [0.0, 0.0, -7.0]);
    }

    #[test]
    fn short_array_is_an_error() {
        let mut vi = vec![];
        let mut dp = vec![0.0; 2];
        let mut int = vec![0.0; 20];
        let mut dpar = 0.0;
        let err =
            writem_store(&vec![1.0, 2.0, 3.0], &mut vi, &mut dp, &mut int, &mut dpar).unwrap_err();
        assert!(err.to_string().contains("2 elements but 3"), "{err}");
    }

    #[test]
    fn string_reads_exactly_n_codes() {
        let vi = [2.0, 5.0, WRITEM_VERSION];
        let codes = [72.0, 69.0, 76.0, 76.0, 79.0];
        // IN exactly n long is enough; one short is an error.
        let s = String::readm(&vi, 20.0, &[], &codes, &[]).unwrap();
        assert_eq!(s, "HELLO");
        let err = String::readm(&vi, 20.0, &[], &codes[..4], &[]).unwrap_err();
        assert!(
            err.to_string().contains("4 elements but ST length is 5"),
            "{err}"
        );
    }

    #[test]
    fn vector_reads_exactly_n_reals() {
        // The READM side of arrays_exactly_n_long_are_enough: DP exactly
        // VI(2) long reads the whole vector; one short is an error, not a
        // panic on the slice.
        let vi = [5.0, 3.0, WRITEM_VERSION];
        let dp = [1.5, -2.0, 7.0];
        let v = Vec::<f64>::readm(&vi, 3.0, &dp, &[], &[]).unwrap();
        assert_eq!(v, [1.5, -2.0, 7.0]);
        let err = Vec::<f64>::readm(&vi, 3.0, &dp[..2], &[], &[]).unwrap_err();
        assert!(
            err.to_string().contains("2 elements but VE length is 3"),
            "{err}"
        );
    }

    #[test]
    fn arrays_exactly_n_long_are_enough() {
        let mut vi = vec![];
        let mut dp = vec![0.0; 3];
        let mut int = vec![0.0; 3];
        let mut dpar = 0.0;
        writem_store(&vec![1.0, 2.0, 3.0], &mut vi, &mut dp, &mut int, &mut dpar).unwrap();
        assert_eq!(dp, [1.0, 2.0, 3.0]);
        assert_eq!(int, [0.0, 0.0, 0.0]);
    }

    #[test]
    #[should_panic(expected = "must be one variable")]
    fn writem_of_an_array_of_non_reals_panics() {
        let x = RosyValue::Arr(vec![RosyValue::RE(1.0), RosyValue::ST("A".into())]);
        let _ = x.writem();
    }

    #[test]
    fn cells_of_each_type() {
        // A VE cell as DPAR of a non-DA: COSY stores RE 0, a VE holds [0].
        let mut vi = vec![];
        let mut dp = vec![0.0; 2];
        let mut int = vec![0.0; 2];
        let mut dpar = vec![9.0, 9.0];
        writem_store(&2.5, &mut vi, &mut dp, &mut int, &mut dpar).unwrap();
        assert_eq!(dpar, [0.0]);
        // A RE cell cannot take VI's three numbers.
        let mut vi_re = 7.0;
        let mut dpar_re = 9.0;
        let err = writem_store(&2.5, &mut vi_re, &mut dp, &mut int, &mut dpar_re).unwrap_err();
        assert!(
            err.to_string().contains("cannot hold the 3 numbers"),
            "{err}"
        );
    }

    #[test]
    fn any_cells_as_arrays() {
        let mut vi = RosyValue::RE(0.0);
        let mut dpar = RosyValue::RE(0.0);
        let mut dp = RosyValue::Arr(vec![RosyValue::RE(9.0); 3]);
        let mut int = RosyValue::VE(vec![9.0; 3]);
        writem_store(&vec![1.0, 2.0], &mut vi, &mut dp, &mut int, &mut dpar).unwrap();
        assert_eq!(
            format!("{dp:?}"),
            format!(
                "{:?}",
                RosyValue::Arr(vec![
                    RosyValue::RE(1.0),
                    RosyValue::RE(2.0),
                    RosyValue::RE(9.0)
                ])
            )
        );
        assert_eq!(
            format!("{int:?}"),
            format!("{:?}", RosyValue::VE(vec![0.0, 0.0, 9.0]))
        );
        let mut not_array = RosyValue::RE(0.0);
        let err = writem_store(&2.5, &mut vi, &mut not_array, &mut int, &mut dpar).unwrap_err();
        assert!(err.to_string().contains("expected an array"), "{err}");
    }

    #[test]
    fn scalar_sources() {
        // READM's inputs may be scalars: a RE DP holds the one number.
        let mut y = 0.0;
        readm_load(
            &mut y,
            &vec![1.0, 1.0, WRITEM_VERSION],
            20.0,
            &2.5,
            &0.0,
            &0.0,
        )
        .unwrap();
        assert_eq!(y, 2.5);
    }

    fn mono(e: &[u8]) -> crate::taylor::Monomial {
        let mut x = [0u8; crate::taylor::MAX_VARS];
        x[..e.len()].copy_from_slice(e);
        crate::taylor::Monomial::new(x)
    }

    fn vec_of(v: &RosyValue) -> Vec<f64> {
        match v {
            RosyValue::VE(x) => x.clone(),
            other => panic!("expected a VE, got {other:?}"),
        }
    }

    /// WRITEM of `x` into arrays of 12 elements prefilled with -7.
    fn store_any(x: &RosyValue) -> (Vec<f64>, Vec<f64>, Vec<f64>, Vec<f64>) {
        let mut vi = RosyValue::RE(0.0);
        let mut dp = vec![-7.0; 12];
        let mut int = vec![-7.0; 12];
        let mut dpar = RosyValue::RE(0.0);
        writem_store(x, &mut vi, &mut dp, &mut int, &mut dpar).unwrap();
        (vec_of(&vi), dp, int, vec_of(&dpar))
    }

    fn read_any(vi: &[f64], dp: &[f64], int: &[f64], dpar: &[f64]) -> Result<RosyValue> {
        let mut y = RosyValue::RE(0.0);
        readm_load(
            &mut y,
            &vi.to_vec(),
            40.0,
            &dp.to_vec(),
            &int.to_vec(),
            &dpar.to_vec(),
        )?;
        Ok(y)
    }

    // Intel COSY 10.2, fx_monomial_lay1.fox (rosy-team/rosy#123 finding
    // 23): DAINI 3 2, X = 1 + 2x1 + 3x2 + 5x1x2 + 7x1^3 + 11x2^3 + 13x1x2^2
    // gives VI = 8 7 201309, DPAR = 3 2, DP = 1 2 7 3 5 13 11 and IN = the
    // COSY numbers 1 2 4 5 6 9 10; X = 2x2 + 3x1^2 gives DP 3 2, IN 3 5;
    // X = 0 gives VI = 8 0; the CD 1.5 + (2+3i)x1 - 4i x2^2 gives VI = 9 6,
    // DP = 1.5 0 2 3 0 -4, IN = 1 0 2 0 8 0.
    #[test]
    #[serial_test::serial]
    fn da_and_cd_layouts_match_cosy() {
        use crate::taylor::{CD, DA, cleanup_taylor, init_taylor};
        use num_complex::Complex64 as C;
        cleanup_taylor();
        init_taylor(3, 2).unwrap();
        let mut x = DA::from_coeffs(Default::default());
        for (e, c) in [
            ([0, 0], 1.0),
            ([1, 0], 2.0),
            ([0, 1], 3.0),
            ([1, 1], 5.0),
            ([3, 0], 7.0),
            ([0, 3], 11.0),
            ([1, 2], 13.0),
        ] {
            x.set_coeff(mono(&e), c);
        }
        let x = RosyValue::DA(x);
        let (vi, dp, int, dpar) = store_any(&x);
        assert_eq!(vi, [8.0, 7.0, 201309.0]);
        assert_eq!(dpar, [3.0, 2.0]);
        assert_eq!(dp[..8], [1.0, 2.0, 7.0, 3.0, 5.0, 13.0, 11.0, -7.0]);
        assert_eq!(int[..8], [1.0, 2.0, 4.0, 5.0, 6.0, 9.0, 10.0, -7.0]);
        let y = read_any(&vi, &dp, &int, &dpar).unwrap();
        assert_eq!(format!("{y:?}"), format!("{x:?}"));

        let mut x2 = DA::from_coeffs(Default::default());
        x2.set_coeff(mono(&[0, 1]), 2.0);
        x2.set_coeff(mono(&[2, 0]), 3.0);
        let (vi, dp, int, _) = store_any(&RosyValue::DA(x2));
        assert_eq!(vi[1], 2.0);
        assert_eq!(dp[..3], [3.0, 2.0, -7.0]);
        assert_eq!(int[..3], [3.0, 5.0, -7.0]);

        let (vi, dp, int, dpar) = store_any(&RosyValue::DA(DA::from_coeffs(Default::default())));
        assert_eq!(vi, [8.0, 0.0, 201309.0]);
        assert_eq!((dp[0], int[0]), (-7.0, -7.0));
        assert_eq!(dpar, [3.0, 2.0]);

        let mut c = CD::from_coeffs(Default::default());
        c.set_coeff(mono(&[0, 0]), C::new(1.5, 0.0));
        c.set_coeff(mono(&[1, 0]), C::new(2.0, 3.0));
        c.set_coeff(mono(&[0, 2]), C::new(0.0, -4.0));
        let c = RosyValue::CD(c);
        let (vi, dp, int, dpar) = store_any(&c);
        assert_eq!(vi, [9.0, 6.0, 201309.0]);
        assert_eq!(dpar, [3.0, 2.0]);
        assert_eq!(dp[..7], [1.5, 0.0, 2.0, 3.0, 0.0, -4.0, -7.0]);
        assert_eq!(int[..7], [1.0, 0.0, 2.0, 0.0, 8.0, 0.0, -7.0]);
        let d = read_any(&vi, &dp, &int, &dpar).unwrap();
        assert_eq!(format!("{d:?}"), format!("{c:?}"));
        cleanup_taylor();
    }

    // Intel COSY 10.2, fx_monomial_rd.fox: READM of arrays laid out as
    // COSY's WRITEM lays them out, DAINI 3 3. A DA from (1.5, 1), (-2, 13),
    // (4, 20) is 1.5 - 2 x2 x3 + 4 x3^3; a CD from (1, 2), (2, 0), (3, 5),
    // (-4, 0) is (1+2i) x1 + (3-4i) x1 x2. Then the DAINI 4 1 and 2 6
    // WRITEM layouts of the same probe.
    #[test]
    #[serial_test::serial]
    fn readm_of_cosy_arrays() {
        use crate::taylor::{cleanup_taylor, init_taylor};
        cleanup_taylor();
        init_taylor(3, 3).unwrap();
        let dpar = [3.0, 3.0];
        let y = read_any(
            &[8.0, 3.0, 201309.0],
            &[1.5, -2.0, 4.0],
            &[1.0, 13.0, 20.0],
            &dpar,
        )
        .unwrap();
        let RosyValue::DA(y) = y else { panic!("a DA") };
        let mut terms: Vec<_> = y
            .coeffs_iter()
            .iter()
            .map(|(m, c)| (m.exponents[..3].to_vec(), *c))
            .collect();
        terms.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert_eq!(
            terms,
            [
                (vec![0, 0, 0], 1.5),
                (vec![0, 0, 3], 4.0),
                (vec![0, 1, 1], -2.0)
            ]
        );
        let d = read_any(
            &[9.0, 4.0, 201309.0],
            &[1.0, 2.0, 3.0, -4.0],
            &[2.0, 0.0, 5.0, 0.0],
            &dpar,
        )
        .unwrap();
        let RosyValue::CD(d) = d else { panic!("a CD") };
        let mut terms: Vec<_> = d
            .coeffs_iter()
            .iter()
            .map(|(m, c)| (m.exponents[..3].to_vec(), (c.re, c.im)))
            .collect();
        terms.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert_eq!(
            terms,
            [(vec![1, 0, 0], (1.0, 2.0)), (vec![1, 1, 0], (3.0, -4.0))]
        );
        // Errors: another setup (COSY's DACHK: "DAINI SETUP INCOMPATIBLE"),
        // a number past the last monomial (20) or not a number, an odd CD
        // length.
        let e = read_any(&[8.0, 1.0, 201309.0], &[1.0], &[1.0], &[3.0, 2.0]).unwrap_err();
        assert!(e.to_string().contains("DAINI setup incompatible"), "{e}");
        let e = read_any(&[8.0, 1.0, 201309.0], &[1.0], &[21.0], &dpar).unwrap_err();
        assert!(e.to_string().contains("monomial number 21"), "{e}");
        assert!(read_any(&[8.0, 1.0, 201309.0], &[1.0], &[20.0], &dpar).is_ok());
        let e = read_any(&[8.0, 1.0, 201309.0], &[1.0], &[0.0], &dpar).unwrap_err();
        assert!(e.to_string().contains("monomial number 0"), "{e}");
        let e = read_any(&[8.0, 1.0, 201309.0], &[1.0], &[2.5], &dpar).unwrap_err();
        assert!(e.to_string().contains("monomial number 2.5"), "{e}");
        let e = read_any(&[9.0, 3.0, 201309.0], &[1.0; 3], &[1.0, 0.0, 2.0], &dpar).unwrap_err();
        assert!(e.to_string().contains("two cells per term"), "{e}");
        let e = read_any(&[8.0, 3.0, 201309.0], &[1.0; 2], &[1.0; 3], &dpar).unwrap_err();
        assert!(e.to_string().contains("3 are needed"), "{e}");

        // DAINI 4 1: 2 + 3x^4 - x gives DP 2 -1 3, IN 1 2 5.
        cleanup_taylor();
        init_taylor(4, 1).unwrap();
        let mut x = crate::taylor::DA::from_coeffs(Default::default());
        x.set_coeff(mono(&[0]), 2.0);
        x.set_coeff(mono(&[4]), 3.0);
        x.set_coeff(mono(&[1]), -1.0);
        let (vi, dp, int, dpar) = store_any(&RosyValue::DA(x));
        assert_eq!((vi, dpar), (vec![8.0, 3.0, 201309.0], vec![4.0, 1.0]));
        assert_eq!(
            (dp[..3].to_vec(), int[..3].to_vec()),
            (vec![2.0, -1.0, 3.0], vec![1.0, 2.0, 5.0])
        );
        // DAINI 2 6: x6 + 2x1x4 + 3x3x6 + 4x2 gives DP 4 2 1 3, IN 3 12 19 22.
        cleanup_taylor();
        init_taylor(2, 6).unwrap();
        let mut x = crate::taylor::DA::from_coeffs(Default::default());
        x.set_coeff(mono(&[0, 0, 0, 0, 0, 1]), 1.0);
        x.set_coeff(mono(&[1, 0, 0, 1, 0, 0]), 2.0);
        x.set_coeff(mono(&[0, 0, 1, 0, 0, 1]), 3.0);
        x.set_coeff(mono(&[0, 1, 0, 0, 0, 0]), 4.0);
        let (vi, dp, int, dpar) = store_any(&RosyValue::DA(x));
        assert_eq!((vi[1], dpar), (4.0, vec![2.0, 6.0]));
        assert_eq!(dp[..4], [4.0, 2.0, 1.0, 3.0]);
        assert_eq!(int[..4], [3.0, 12.0, 19.0, 22.0]);
        cleanup_taylor();
    }

    // Intel COSY 10.2, fx_monomial_w.fox: DANOTW 1 2 1, DAINI 4 3, X = 1 +
    // 2x1 + 3x2 + 5x3 + 7x2x3 gives DPAR = 4 3 1 2 1, DP 1 2 3 5 7 and IN
    // 1 2 4 10 13; DANOT 2 leaves DPAR's order at 3 (fx_monomial_rd.fox).
    #[test]
    #[serial_test::serial]
    fn weights_and_danot_in_the_setup() {
        use crate::taylor::{
            DA, cleanup_taylor, init_taylor, set_truncation_order, set_weight_vector,
        };
        cleanup_taylor();
        set_weight_vector(vec![1, 2, 1]).unwrap();
        init_taylor(4, 3).unwrap();
        let mut x = DA::from_coeffs(Default::default());
        for (e, c) in [
            ([0, 0, 0], 1.0),
            ([1, 0, 0], 2.0),
            ([0, 2, 0], 3.0),
            ([0, 0, 1], 5.0),
            ([0, 2, 1], 7.0),
        ] {
            x.set_coeff(mono(&e), c);
        }
        let x = RosyValue::DA(x);
        let (vi, dp, int, dpar) = store_any(&x);
        assert_eq!(dpar, [4.0, 3.0, 1.0, 2.0, 1.0]);
        assert_eq!(vi[1], 5.0);
        assert_eq!(dp[..5], [1.0, 2.0, 3.0, 5.0, 7.0]);
        assert_eq!(int[..5], [1.0, 2.0, 4.0, 10.0, 13.0]);
        assert_eq!(
            format!("{:?}", read_any(&vi, &dp, &int, &dpar).unwrap()),
            format!("{x:?}")
        );
        let e = read_any(&vi, &dp, &int, &[4.0, 3.0]).unwrap_err();
        assert!(e.to_string().contains("weight mismatches"), "{e}");
        cleanup_taylor();
        init_taylor(3, 3).unwrap();
        set_truncation_order(2).unwrap();
        let (_, _, _, dpar) = store_any(&RosyValue::DA(DA::variable(1).unwrap()));
        assert_eq!(dpar, [3.0, 3.0]);
        cleanup_taylor();
    }

    // COSY's READM checks (Intel COSY 10.2, probes fx_monomial_m2..m4,
    // m7, m8, m1): "2ND ARGUMENT (VE) TOO SHORT" for VI = 8&2; "THE VERSION
    // ID 1 INCOMPATIBLE"; "ARRAY LENGTH (3RD ARGUMENT) TOO SHORT" for
    // length 2 and three cells; VI(2) = 2.6 reads 3 cells and 2.4 reads 2
    // (NINT); VI(2) = -1 reads none (the zero DA); type code 8.4 is a DA.
    #[test]
    #[serial_test::serial]
    fn readm_header_like_cosy() {
        use crate::taylor::{DA, cleanup_taylor, init_taylor};
        cleanup_taylor();
        init_taylor(3, 2).unwrap();
        let dp = [1.5, 2.0, 4.0, 8.0];
        let int = [1.0, 2.0, 10.0, 5.0];
        let dpar = [3.0, 2.0];
        let terms = |vi: &[f64], len: f64| -> Result<usize> {
            Ok(DA::readm(vi, len, &dp, &int, &dpar)?.num_terms())
        };
        let e = terms(&[8.0, 2.0], 20.0).unwrap_err();
        assert!(
            e.to_string().contains("2nd argument (VE) is too short"),
            "{e}"
        );
        let e = terms(&[8.0, 2.0, 1.0], 20.0).unwrap_err();
        assert!(
            e.to_string().contains("version ID 1 is incompatible"),
            "{e}"
        );
        let e = terms(&[8.0, 3.0, WRITEM_VERSION], 2.0).unwrap_err();
        assert!(e.to_string().contains("3rd argument) 2 too short"), "{e}");
        assert_eq!(terms(&[8.0, 3.0, WRITEM_VERSION], 3.0).unwrap(), 3);
        assert_eq!(terms(&[8.0, 2.6, WRITEM_VERSION], 20.0).unwrap(), 3);
        assert_eq!(terms(&[8.0, 2.4, WRITEM_VERSION], 20.0).unwrap(), 2);
        assert_eq!(terms(&[8.0, 4.0, WRITEM_VERSION], 20.0).unwrap(), 4);
        assert_eq!(terms(&[8.0, -1.0, WRITEM_VERSION], 20.0).unwrap(), 0);
        assert_eq!(terms(&[8.4, 1.0, WRITEM_VERSION], 20.0).unwrap(), 1);
        // Cells past the end of DP or IN: an error, whichever is short.
        let e = DA::readm(&[8.0, 3.0, WRITEM_VERSION], 20.0, &dp[..2], &int, &dpar).unwrap_err();
        assert!(e.to_string().contains("2 and 4 elements but 3"), "{e}");
        let e = DA::readm(&[8.0, 3.0, WRITEM_VERSION], 20.0, &dp, &int[..2], &dpar).unwrap_err();
        assert!(e.to_string().contains("4 and 2 elements but 3"), "{e}");
        let e = crate::taylor::CD::readm(&[9.0, 3.0, WRITEM_VERSION], 20.0, &dp[..2], &int, &dpar)
            .unwrap_err();
        assert!(e.to_string().contains("2 and 4 elements but 3"), "{e}");
        let e = crate::taylor::CD::readm(&[9.0, 3.0, WRITEM_VERSION], 20.0, &dp, &int[..2], &dpar)
            .unwrap_err();
        assert!(e.to_string().contains("4 and 2 elements but 3"), "{e}");
        cleanup_taylor();
    }

    // COSY rounds the type code (NINT) and retypes the destination
    // (fx_monomial_m8.fox: READM of a RE into a variable that held a DA
    // gives TYPE 1). An untyped destination does the same; a typed one
    // can't change its type, so a code for another type is an error. 8.5
    // rounds to 9, a CD.
    #[test]
    #[serial_test::serial]
    fn readm_type_codes() {
        use crate::taylor::{CD, DA, cleanup_taylor, init_taylor};
        cleanup_taylor();
        init_taylor(3, 2).unwrap();
        let v = |code: f64| [code, 1.0, WRITEM_VERSION];
        let (dp, int, dpar) = ([2.5], [1.0], [3.0, 2.0]);
        assert!(DA::readm(&v(8.0), 20.0, &dp, &int, &dpar).is_ok());
        assert!(DA::readm(&v(8.49), 20.0, &dp, &int, &dpar).is_ok());
        for bad in [8.5, 9.0, 7.0, 1.0] {
            let e = DA::readm(&v(bad), 20.0, &dp, &int, &dpar).unwrap_err();
            assert!(e.to_string().contains("type code mismatch"), "{bad}: {e}");
        }
        assert!(
            CD::readm(
                &[8.5, 2.0, WRITEM_VERSION],
                20.0,
                &[1.0, 0.0],
                &[1.0, 0.0],
                &dpar
            )
            .is_ok()
        );
        assert!(CD::readm(&v(8.0), 20.0, &dp, &int, &dpar).is_err());
        assert_eq!(f64::readm(&v(1.0), 20.0, &dp, &int, &[]).unwrap(), 2.5);
        assert!(f64::readm(&v(8.0), 20.0, &dp, &int, &[]).is_err());
        assert!(f64::readm(&v(2.0), 20.0, &dp, &int, &[]).is_err());
        assert!(String::readm(&v(1.0), 20.0, &dp, &int, &[]).is_err());
        assert!(bool::readm(&v(1.0), 20.0, &dp, &int, &[]).is_err());
        assert!(num_complex::Complex64::readm(&v(1.0), 20.0, &[1.0, 2.0], &int, &[]).is_err());
        assert!(Vec::<f64>::readm(&v(1.0), 20.0, &dp, &int, &[]).is_err());
        let mut y = RosyValue::DA(DA::variable(1).unwrap());
        readm_load(
            &mut y,
            &v(1.0).to_vec(),
            20.0,
            &dp.to_vec(),
            &int.to_vec(),
            &dpar.to_vec(),
        )
        .unwrap();
        assert!(matches!(y, RosyValue::RE(x) if x == 2.5), "{y:?}");
        cleanup_taylor();
    }

    #[test]
    fn round_trip_through_any_and_long_arrays() {
        // READM reads only the first n elements of the (longer) arrays.
        for x in [
            RosyValue::RE(2.5),
            RosyValue::ST("HI".into()),
            RosyValue::LO(true),
            RosyValue::CM(num_complex::Complex64::new(1.0, -1.0)),
            RosyValue::VE(vec![4.0, 5.0]),
            RosyValue::Arr(vec![RosyValue::RE(4.0), RosyValue::RE(5.0)]),
        ] {
            let mut vi = RosyValue::RE(0.0);
            let mut dp = vec![RosyValue::RE(9.0); 8];
            let mut int = vec![RosyValue::RE(9.0); 8];
            let mut dpar = RosyValue::RE(0.0);
            writem_store(&x, &mut vi, &mut dp, &mut int, &mut dpar).unwrap();
            let mut y = RosyValue::RE(0.0);
            readm_load(&mut y, &vi, 20.0, &dp, &int, &dpar).unwrap();
            let want = match &x {
                RosyValue::Arr(a) => RosyValue::VE(a.iter().map(|v| v.as_f64()).collect()),
                other => other.clone(),
            };
            assert_eq!(format!("{y:?}"), format!("{want:?}"));
        }
    }
}
