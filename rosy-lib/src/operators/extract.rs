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
        (CD, RE) | (CD, VE) => Some(RosyType::CM()),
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

// DA | RE -> RE (extract 1D DA coefficient for supplied exponent)
//
// COSY semantics: the RE value is the exponent of the first variable.
// `DA(1) | 1` extracts the coefficient of x1^1 from the DA representing x1,
// which is 1.0.
impl RosyExtract<&RE> for &DA {
    type Output = RE;

    fn rosy_extract(self, index: &RE) -> Result<Self::Output> {
        let exp = *index as u8;
        let mut exponents = [0u8; crate::taylor::MAX_VARS];
        exponents[0] = exp;
        let monomial = Monomial::new(exponents);
        Ok(self.get_coeff(&monomial))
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
        let mut exponents = [0u8; crate::taylor::MAX_VARS];
        for (i, &val) in index.iter().enumerate() {
            exponents[i] = val as u8;
        }
        let monomial = Monomial::new(exponents);
        Ok(self.get_coeff(&monomial))
    }
}

// CD | RE -> CM (extract 1D CD coefficient for supplied exponent)
//
// COSY semantics: the RE value is the exponent of the first variable.
// `CD(1) | 1` extracts the coefficient of x1^1 from the CD representing x1,
// which is (1.0, 0.0).
impl RosyExtract<&RE> for &CD {
    type Output = CM;

    fn rosy_extract(self, index: &RE) -> Result<Self::Output> {
        let exp = *index as u8;
        let mut exponents = [0u8; crate::taylor::MAX_VARS];
        exponents[0] = exp;
        let monomial = Monomial::new(exponents);
        Ok(self.get_coeff(&monomial))
    }
}

// CD | VE -> CM (extract CD coefficient by exponent vector)
impl RosyExtract<&VE> for &CD {
    type Output = CM;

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
        let mut exponents = [0u8; crate::taylor::MAX_VARS];
        for (i, &val) in index.iter().enumerate() {
            exponents[i] = val as u8;
        }
        let monomial = Monomial::new(exponents);
        Ok(self.get_coeff(&monomial))
    }
}
