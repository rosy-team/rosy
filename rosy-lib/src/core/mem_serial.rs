//! Memory serialization runtime support for Rosy.
//!
//! Implements WRITEM/READM semantics: serialize a Rosy variable into parallel
//! arrays (double-precision part, integer metadata part, DA parameters) and
//! deserialize back again.
//!
//! ## Rosy serialization format
//!
//! WRITEM fills four outputs, laid out as Intel COSY 10.2 does for RE, ST,
//! LO, CM and VE (rosy-team/rosy#123 finding 23):
//!
//! - `var_info` (a VE) — `[type_code, n, 201309]`
//! - `dp_array` (an array) — elements 1..n: the numbers (RE: the value, CM:
//!   re and im, VE: the elements, ST and LO: zeros); later elements untouched
//! - `int_array` (an array) — elements 1..n: ST character codes, LO 1/0,
//!   zeros otherwise
//! - `da_params` — RE 0 for every type but DA/CD, which give `[order, nv]`
//!
//! DA and CD keep Rosy's own layout (one coefficient per term in
//! `dp_array`, MAX_VARS exponents per term in `int_array`), which round-trips
//! through READM but is not COSY's: COSY stores one monomial number per term.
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
//! These equal `TYPE` of the same value. Rosy before 1.15.6 wrote 6 for DA
//! and 7 for CD; READM still accepts those.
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
    /// A code older Rosy versions wrote for this type, still accepted.
    fn legacy_type_code() -> Option<f64> {
        None
    }
    fn accepts_type_code(code: f64) -> bool {
        (code - Self::expected_type_code()).abs() <= 0.5
            || Self::legacy_type_code().is_some_and(|l| (code - l).abs() <= 0.5)
    }

    fn readm(
        var_info: &[f64],
        length: f64,
        dp_array: &[f64],
        int_array: &[f64],
        da_params: &[f64],
    ) -> Result<Self>;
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
        _length: f64,
        dp_array: &[f64],
        _int_array: &[f64],
        _da_params: &[f64],
    ) -> Result<Self> {
        // Fix #1: bounds check before var_info[1] access
        if var_info.len() < 2 {
            bail!("READM: var_info has fewer than 2 elements (too short to read type/length)");
        }
        // Fix #2: type code validation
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
        _length: f64,
        _dp_array: &[f64],
        int_array: &[f64],
        _da_params: &[f64],
    ) -> Result<Self> {
        if var_info.len() < 2 {
            bail!("READM: var_info has fewer than 2 elements (too short to read type/length)");
        }
        let type_code = var_info[0];
        if !Self::accepts_type_code(type_code) {
            bail!(
                "READM: type code mismatch — buffer contains type {type_code} but expected {} (ST)",
                Self::expected_type_code()
            );
        }
        let n = var_info[1] as usize;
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
        _length: f64,
        _dp_array: &[f64],
        int_array: &[f64],
        _da_params: &[f64],
    ) -> Result<Self> {
        if var_info.len() < 2 {
            bail!("READM: var_info has fewer than 2 elements (too short to read type/length)");
        }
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
        _length: f64,
        dp_array: &[f64],
        _int_array: &[f64],
        _da_params: &[f64],
    ) -> Result<Self> {
        if var_info.len() < 2 {
            bail!("READM: var_info has fewer than 2 elements (too short to read type/length)");
        }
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
        _length: f64,
        dp_array: &[f64],
        _int_array: &[f64],
        _da_params: &[f64],
    ) -> Result<Self> {
        // Fix #1: bounds check before var_info[1] access
        if var_info.len() < 2 {
            bail!("READM: var_info has fewer than 2 elements (too short to read type/length)");
        }
        // Fix #2: type code validation
        let type_code = var_info[0];
        if !Self::accepts_type_code(type_code) {
            bail!(
                "READM: type code mismatch — buffer contains type {type_code} but expected {} (VE)",
                Self::expected_type_code()
            );
        }
        // Use the stored payload_length from var_info[1] (authoritative)
        let n = var_info[1] as usize;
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
// DA (DA<f64>)
//
// Serialization format:
//   dp_array  = [coeff_0, coeff_1, ...]    (one entry per nonzero term)
//   int_array = [exp_0_0, exp_0_1, ..., exp_0_{MAX_VARS-1},
//                exp_1_0, ..., ...]         (MAX_VARS entries per term)
//   da_params = [max_order, num_vars]
// ──────────────────────────────────────────────────────────────────────────────

impl RosyWritem for crate::taylor::DA {
    fn writem(&self) -> (Vec<f64>, Vec<f64>, Vec<f64>, Vec<f64>) {
        use crate::taylor::{MAX_VARS, get_config};

        let rt_cfg = get_config().expect("Taylor system not initialized");
        let order = rt_cfg.max_order as f64;
        let nv = rt_cfg.num_vars as f64;

        let terms = self.coeffs_iter();
        let mut dp: Vec<f64> = Vec::with_capacity(terms.len());
        let mut int: Vec<f64> = Vec::with_capacity(terms.len() * MAX_VARS);

        for (monomial, coeff) in &terms {
            dp.push(*coeff);
            for i in 0..MAX_VARS {
                int.push(monomial.exponents[i] as f64);
            }
        }

        let da_params = vec![order, nv];
        let var_info = vec![8.0, dp.len() as f64, WRITEM_VERSION];
        (var_info, dp, int, da_params)
    }
}

impl RosyReadm for crate::taylor::DA {
    fn expected_type_code() -> f64 {
        8.0
    }
    fn legacy_type_code() -> Option<f64> {
        Some(6.0)
    }

    fn readm(
        var_info: &[f64],
        _length: f64,
        dp_array: &[f64],
        int_array: &[f64],
        da_params: &[f64],
    ) -> Result<Self> {
        use crate::taylor::{DA, MAX_VARS, Monomial, get_config};
        use rustc_hash::FxHashMap;

        // Fix #1: bounds check before var_info[1] access
        if var_info.len() < 2 {
            bail!("READM: var_info has fewer than 2 elements (too short to read type/length)");
        }
        // Fix #2: type code validation
        let type_code = var_info[0];
        if !Self::accepts_type_code(type_code) {
            bail!(
                "READM: type code mismatch — buffer contains type {type_code} but expected {} (DA)",
                Self::expected_type_code()
            );
        }

        // Fix #3: DA config compatibility check
        if da_params.len() >= 2 {
            let buf_order = da_params[0] as u32;
            let buf_nv = da_params[1] as usize;
            let rt_cfg = get_config()
                .map_err(|e| anyhow::anyhow!("READM: Taylor system not initialized: {}", e))?;
            if buf_order != rt_cfg.max_order || buf_nv != rt_cfg.num_vars {
                bail!(
                    "READM: DA config mismatch — buffer has order={buf_order}, nv={buf_nv} \
                     but current DAINI has order={}, nv={}",
                    rt_cfg.max_order,
                    rt_cfg.num_vars
                );
            }
        }

        let n_terms = var_info[1] as usize;
        let expected_int_len = n_terms * MAX_VARS;

        if dp_array.len() < n_terms {
            bail!(
                "READM: dp_array has {} entries but expected {} DA terms",
                dp_array.len(),
                n_terms
            );
        }
        if int_array.len() < expected_int_len {
            bail!(
                "READM: int_array has {} entries but expected {} ({}*{})",
                int_array.len(),
                expected_int_len,
                n_terms,
                MAX_VARS
            );
        }

        let mut hash_coeffs: FxHashMap<Monomial, f64> = FxHashMap::default();
        for i in 0..n_terms {
            let coeff = dp_array[i];
            let base = i * MAX_VARS;
            let mut exponents = [0u8; MAX_VARS];
            for j in 0..MAX_VARS {
                exponents[j] = int_array[base + j] as u8;
            }
            let mono = Monomial::new(exponents);
            hash_coeffs.insert(mono, coeff);
        }

        Ok(DA::from_coeffs(hash_coeffs))
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// CD (DA<Complex64>) — analogous to DA but stores (re, im) pairs in dp_array
// ──────────────────────────────────────────────────────────────────────────────

impl RosyWritem for crate::taylor::CD {
    fn writem(&self) -> (Vec<f64>, Vec<f64>, Vec<f64>, Vec<f64>) {
        use crate::taylor::{MAX_VARS, get_config};

        let rt_cfg = get_config().expect("Taylor system not initialized");
        let order = rt_cfg.max_order as f64;
        let nv = rt_cfg.num_vars as f64;

        let terms = self.coeffs_iter();
        let mut dp: Vec<f64> = Vec::with_capacity(terms.len() * 2);
        let mut int: Vec<f64> = Vec::with_capacity(terms.len() * MAX_VARS);

        for (monomial, coeff) in &terms {
            dp.push(coeff.re);
            dp.push(coeff.im);
            for i in 0..MAX_VARS {
                int.push(monomial.exponents[i] as f64);
            }
        }

        // n_terms = dp.len() / 2  — store that as the payload length
        let n_terms = terms.len() as f64;
        let da_params = vec![order, nv];
        let var_info = vec![9.0, n_terms, WRITEM_VERSION];
        (var_info, dp, int, da_params)
    }
}

impl RosyReadm for crate::taylor::CD {
    fn expected_type_code() -> f64 {
        9.0
    }
    fn legacy_type_code() -> Option<f64> {
        Some(7.0)
    }

    fn readm(
        var_info: &[f64],
        _length: f64,
        dp_array: &[f64],
        int_array: &[f64],
        da_params: &[f64],
    ) -> Result<Self> {
        use crate::taylor::{CD, MAX_VARS, Monomial, get_config};
        use num_complex::Complex64;
        use rustc_hash::FxHashMap;

        // Fix #1: bounds check before var_info[1] access
        if var_info.len() < 2 {
            bail!("READM: var_info has fewer than 2 elements (too short to read type/length)");
        }
        // Fix #2: type code validation
        let type_code = var_info[0];
        if !Self::accepts_type_code(type_code) {
            bail!(
                "READM: type code mismatch — buffer contains type {type_code} but expected {} (CD)",
                Self::expected_type_code()
            );
        }

        // Fix #3: CD config compatibility check
        if da_params.len() >= 2 {
            let buf_order = da_params[0] as u32;
            let buf_nv = da_params[1] as usize;
            let rt_cfg = get_config()
                .map_err(|e| anyhow::anyhow!("READM: Taylor system not initialized: {}", e))?;
            if buf_order != rt_cfg.max_order || buf_nv != rt_cfg.num_vars {
                bail!(
                    "READM: CD config mismatch — buffer has order={buf_order}, nv={buf_nv} \
                     but current DAINI has order={}, nv={}",
                    rt_cfg.max_order,
                    rt_cfg.num_vars
                );
            }
        }

        let n_terms = var_info[1] as usize;
        let expected_dp = n_terms * 2;
        let expected_int = n_terms * MAX_VARS;

        if dp_array.len() < expected_dp {
            bail!(
                "READM: dp_array has {} entries but expected {} for CD ({} terms * 2)",
                dp_array.len(),
                expected_dp,
                n_terms
            );
        }
        if int_array.len() < expected_int {
            bail!(
                "READM: int_array has {} entries but expected {} for CD",
                int_array.len(),
                expected_int
            );
        }

        let mut hash_coeffs: FxHashMap<Monomial, Complex64> = FxHashMap::default();
        for i in 0..n_terms {
            let re = dp_array[i * 2];
            let im = dp_array[i * 2 + 1];
            let coeff = Complex64::new(re, im);
            let base = i * MAX_VARS;
            let mut exponents = [0u8; MAX_VARS];
            for j in 0..MAX_VARS {
                exponents[j] = int_array[base + j] as u8;
            }
            let mono = Monomial::new(exponents);
            hash_coeffs.insert(mono, coeff);
        }

        Ok(CD::from_coeffs(hash_coeffs))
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
            6 | 8 => V::DA(crate::taylor::DA::readm(
                args.0, args.1, args.2, args.3, args.4,
            )?),
            7 | 9 => V::CD(crate::taylor::CD::readm(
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

    #[test]
    #[serial_test::serial]
    fn da_and_cd_round_trip_through_any() {
        use crate::taylor::{CD, DA, Monomial, cleanup_taylor, init_taylor};
        cleanup_taylor();
        init_taylor(2, 2).unwrap();
        let mut d = DA::variable(1).unwrap();
        d.set_coeff(Monomial::constant(), 1.5);
        let mut c = CD::variable(2).unwrap();
        c.set_coeff(Monomial::constant(), num_complex::Complex64::new(0.5, -1.0));
        for (x, legacy) in [
            (RosyValue::DA(d.clone()), 6.0),
            (RosyValue::CD(c.clone()), 7.0),
        ] {
            let mut vi = RosyValue::RE(0.0);
            let mut dp = vec![0.0; 40];
            let mut int = vec![0.0; 40];
            let mut dpar = RosyValue::RE(0.0);
            writem_store(&x, &mut vi, &mut dp, &mut int, &mut dpar).unwrap();
            assert_eq!(
                format!("{dpar:?}"),
                format!("{:?}", RosyValue::VE(vec![2.0, 2.0]))
            );
            let mut y = RosyValue::RE(0.0);
            readm_load(&mut y, &vi, 20.0, &dp, &int, &dpar).unwrap();
            assert_eq!(format!("{y:?}"), format!("{x:?}"));
            // Rosy before 1.15.6 wrote 6 (DA) and 7 (CD).
            let RosyValue::VE(mut old) = vi else {
                panic!("VI is a vector")
            };
            old[0] = legacy;
            let mut z = RosyValue::RE(0.0);
            readm_load(&mut z, &old, 20.0, &dp, &int, &dpar).unwrap();
            assert_eq!(format!("{z:?}"), format!("{x:?}"));
        }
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
