//! Extraction operator for Rosy types.

use anyhow::{Result, bail};

use crate::taylor::monomial::Monomial;
use crate::{CD, CM, DA, RE, ST, VE};
use crate::{RosyBaseType, RosyType};

pub fn get_return_type(base: &RosyType, index: &RosyType) -> Option<RosyType> {
    use RosyBaseType::*;
    match crate::operators::dim0(base, index)? {
        (ST, RE) | (ST, VE) => Some(RosyType::ST()),
        (RE, RE) | (RE, VE) => Some(RosyType::RE()),
        (CM, RE) | (VE, RE) | (DA, RE) | (DA, VE) => Some(RosyType::RE()),
        // COSY: `V|(3&3)` is the real `V|3`; `V|(2&4)` is a vector. Which one
        // depends on the range's values, so the result is a cell.
        (VE, VE) => Some(RosyType::ANY()),
        // COSY: a CD coefficient is a complex number, but past the DAINI
        // order it is the real 0 (DAPIC). That depends on the index's value.
        (CD, RE) | (CD, VE) => Some(RosyType::ANY()),
        _ => None,
    }
}

/// Trait for extracting components from Rosy data types
pub trait RosyExtract<T> {
    type Output;
    fn rosy_extract(self, index: T) -> Result<Self::Output>;
}

/// The bytes `lo..hi` (0-based) of a string as a string. COSY strings are
/// bytes, so `|` and SUBSTR count bytes: in 'éab' the `é` is two bytes and
/// 'éab'|4 is 'b'. A range that cuts a multi-byte character can't be a Rust
/// string; the cut character becomes U+FFFD.
pub(crate) fn byte_substring(s: &str, lo: usize, hi: usize) -> String {
    match s.get(lo..hi) {
        Some(sub) => sub.to_string(),
        None => String::from_utf8_lossy(&s.as_bytes()[lo..hi]).into_owned(),
    }
}

// ST | RE -> ST (the i-th byte, see `byte_substring`)
impl RosyExtract<&RE> for &ST {
    type Output = ST;

    fn rosy_extract(self, index: &RE) -> Result<Self::Output> {
        let idx = crate::rosy_round_index(*index);
        if idx == 0 || idx > self.len() {
            bail!("String index {} out of bounds (1-{})", idx, self.len());
        }

        // ASCII byte: the character itself. PHAD's PARSETEXT reads each input
        // line one `LINE|I` at a time, so this path stays cheap.
        let b = self.as_bytes()[idx - 1];
        if b.is_ascii() {
            return Ok(char::from(b).to_string());
        }
        Ok(byte_substring(self, idx - 1, idx))
    }
}

// ST | VE -> ST (substring by byte range, see `byte_substring`)
impl RosyExtract<&VE> for &ST {
    type Output = ST;

    fn rosy_extract(self, index: &VE) -> Result<Self::Output> {
        if index.len() != 2 {
            bail!(
                "String extraction with vector index requires exactly two elements (start and end)"
            );
        }

        let start = crate::rosy_round_index(index[0]);
        let end = crate::rosy_round_index(index[1]);

        if start == 0 || end == 0 || start > self.len() || end > self.len() || start > end {
            bail!(
                "String index range {}-{} out of bounds (1-{})",
                start,
                end,
                self.len()
            );
        }

        Ok(byte_substring(self, start - 1, end))
    }
}

// RE | RE -> RE. A real is a vector of length 1: `R|1` is R, any other
// (rounded) index is COSY's `$$$ ERROR IN VELGET, INDEX IS OUT OF BOUND /
// INDEX, BOUND = 2, 1` (rosy-team/rosy#123 finding 4; it used to give 0).
impl RosyExtract<&RE> for &RE {
    type Output = RE;
    fn rosy_extract(self, index: &RE) -> Result<Self::Output> {
        let idx = crate::rosy_round_index(*index);
        if idx == 1 {
            Ok(*self)
        } else {
            bail!("VELGET: index is out of bound: index {idx}, bound 1")
        }
    }
}

impl RosyExtract<&VE> for &RE {
    type Output = RE;
    fn rosy_extract(self, _index: &VE) -> Result<Self::Output> {
        Ok(*self)
    }
}

// CM | RE -> RE (extract real or imaginary part)
impl RosyExtract<&RE> for &CM {
    type Output = RE;

    fn rosy_extract(self, index: &RE) -> Result<Self::Output> {
        // COSY rounds the index (C|1.5 is the imaginary part).
        match crate::rosy_round_index(*index) {
            1 => Ok(self.re), // Real part
            2 => Ok(self.im), // Imaginary part
            _ => bail!(
                "Complex number index must be 1 (real) or 2 (imaginary), found {}",
                index
            ),
        }
    }
}

// VE | RE -> RE (extract i-th component)
impl RosyExtract<&RE> for &VE {
    type Output = RE;

    fn rosy_extract(self, index: &RE) -> Result<Self::Output> {
        let idx = crate::rosy_round_index(*index);
        if idx == 0 || idx > self.len() {
            bail!("Vector index {} out of bounds (1-{})", idx, self.len());
        }

        // Rosy uses 1-based indexing
        Ok(self[idx - 1])
    }
}

// VE | VE -> VE (extract subvector by range)
impl RosyExtract<&VE> for &VE {
    type Output = VE;

    fn rosy_extract(self, index: &VE) -> Result<Self::Output> {
        if index.len() != 2 {
            bail!(
                "Vector extraction with vector index requires exactly two elements (start and end)"
            );
        }

        let start = crate::rosy_round_index(index[0]);
        let end = crate::rosy_round_index(index[1]);

        if start == 0 || end == 0 || start > self.len() || end > self.len() || start > end {
            bail!(
                "Vector index range {}-{} out of bounds (1-{})",
                start,
                end,
                self.len()
            );
        }

        // Rosy uses 1-based indexing
        Ok(self[start - 1..end].to_vec())
    }
}

/// The monomial `DA|r` / `DA|(e1&e2&...)` names, as COSY's DAPIC reads it:
/// each exponent is rounded to the nearest integer (Fortran NINT, halves away
/// from zero, so `F|1.5` is the x1^2 coefficient and `F|0.6` the x1 one), and
/// a negative one stops the program (`$$$ ERROR IN DAPIC, NEGATIVE EXPONENT IS
/// GIVEN`). `None` means a total order no series can hold, whose coefficient
/// is zero (COSY: above the DAINI order). Rosy used to truncate (`as u8`), so
/// `F|1.7` read x1 and a negative exponent read the constant part.
fn dapic_monomial(index: &[f64]) -> Result<Option<Monomial>> {
    let mut exponents = [0u8; crate::taylor::MAX_VARS];
    let mut total = 0u64;
    for (i, &e) in index.iter().enumerate() {
        let e = e.round();
        // NaN too: Intel's NINT gives a negative integer for it.
        if !(e >= 0.0) {
            bail!(
                "$$$ ERROR IN DAPIC, NEGATIVE EXPONENT IS GIVEN (exponent {})",
                index[i]
            );
        }
        // Saturates for huge values; the total below catches them.
        let e = e as u64;
        total = total.saturating_add(e);
        if let Some(slot) = exponents.get_mut(i) {
            *slot = e.min(u8::MAX as u64) as u8;
        }
    }
    // A total past 255 is past any order, and its exponents don't fit a u8.
    if total > u8::MAX as u64 {
        return Ok(None);
    }
    Ok(Some(Monomial::new(exponents)))
}

// DA | RE -> RE (extract 1D DA coefficient for supplied exponent)
//
// COSY semantics: the RE value is the exponent of the first variable.
// `DA(1) | 1` extracts the coefficient of x1^1 from the DA representing x1,
// which is 1.0.
impl RosyExtract<&RE> for &DA {
    type Output = RE;

    fn rosy_extract(self, index: &RE) -> Result<Self::Output> {
        Ok(match dapic_monomial(std::slice::from_ref(index))? {
            Some(monomial) => self.get_coeff(&monomial),
            None => Default::default(),
        })
    }
}

// DA | VE -> RE (extract DA coefficient by exponent vector)
impl RosyExtract<&VE> for &DA {
    type Output = RE;

    fn rosy_extract(self, index: &VE) -> Result<Self::Output> {
        let config = crate::taylor::get_config()
            .map_err(|e| anyhow::anyhow!("DA extraction requires initialized Taylor: {}", e))?;
        if index.len() > config.num_vars as usize {
            bail!(
                "Exponent vector length {} exceeds number of DA variables {}",
                index.len(),
                config.num_vars
            );
        }
        Ok(match dapic_monomial(index)? {
            Some(monomial) => self.get_coeff(&monomial),
            None => Default::default(),
        })
    }
}

/// A CD coefficient as COSY's DAPIC gives it: the complex coefficient, or
/// the real 0 when the exponents add up past the DAINI order (`IO.GT.NOMAX`:
/// NTYP = NRE, 0). Intel COSY 10.2, probe fx_conv_ve2.fox: with DAINI order
/// 2, `C|2` of a CD is the complex 0 and `C|3` the real 0 (TYPE 1). Rosy
/// gave the complex 0 for both.
fn cd_coefficient(cd: &CD, monomial: Option<Monomial>) -> Result<crate::RosyValue> {
    let nomax = crate::taylor::get_runtime()
        .map(|rt| rt.init_order)
        .unwrap_or(u32::MAX);
    Ok(match monomial {
        Some(m) if u32::from(m.total_order) <= nomax => crate::RosyValue::CM(cd.get_coeff(&m)),
        _ => crate::RosyValue::RE(0.0),
    })
}

// CD | RE -> CM, or RE 0 past the DAINI order (see `cd_coefficient`)
//
// COSY semantics: the RE value is the exponent of the first variable.
// `CD(1) | 1` extracts the coefficient of x1^1 from the CD representing x1,
// which is (1.0, 0.0).
impl RosyExtract<&RE> for &CD {
    type Output = crate::RosyValue;

    fn rosy_extract(self, index: &RE) -> Result<Self::Output> {
        cd_coefficient(self, dapic_monomial(std::slice::from_ref(index))?)
    }
}

// CD | VE -> CM, or RE 0 past the DAINI order (see `cd_coefficient`)
impl RosyExtract<&VE> for &CD {
    type Output = crate::RosyValue;

    fn rosy_extract(self, index: &VE) -> Result<Self::Output> {
        let config = crate::taylor::get_config()
            .map_err(|e| anyhow::anyhow!("CD extraction requires initialized Taylor: {}", e))?;
        if index.len() > config.num_vars as usize {
            bail!(
                "Exponent vector length {} exceeds number of CD variables {}",
                index.len(),
                config.num_vars
            );
        }
        cd_coefficient(self, dapic_monomial(index)?)
    }
}

/// rosy-team/rosy#123 finding 59, the edge of the u8 exponents: with DAINI
/// order 255 in one variable, x^255 is a real monomial and F|255 reads its
/// coefficient; 254.5 rounds to 255; 255.4999 too; 256 is past any order.
/// COSY can't take this order (LNO = 99), so the values are by hand:
/// F = 7 + 3 x^255.
#[cfg(test)]
mod dapic_order_255 {
    use super::*;

    #[test]
    #[serial_test::serial]
    fn exponent_255_is_read_and_256_is_zero() {
        crate::taylor::config::cleanup_taylor();
        crate::taylor::config::init_taylor(255, 1).unwrap();
        let mut f = DA::constant(7.0);
        let mut e = [0u8; crate::taylor::MAX_VARS];
        e[0] = 255;
        f.set_coeff(Monomial::new(e), 3.0);
        for (r, want) in [
            (255.0, 3.0),
            (254.5, 3.0),
            (255.4999, 3.0),
            (256.0, 0.0),
            (0.0, 7.0),
        ] {
            assert_eq!(RosyExtract::rosy_extract(&f, &r).unwrap(), want, "F|{r}");
        }
        assert_eq!(RosyExtract::rosy_extract(&f, &vec![255.0]).unwrap(), 3.0);
        assert_eq!(RosyExtract::rosy_extract(&f, &vec![256.0]).unwrap(), 0.0);
        crate::taylor::config::cleanup_taylor();
    }
}
