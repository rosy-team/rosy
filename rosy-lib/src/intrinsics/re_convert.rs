use crate::RosyType;
use crate::{CM, DA, RE, ST, VE};

/// Get the return type of RE() for a given input type.
pub fn get_return_type(input: &RosyType) -> Option<RosyType> {
    match input {
        t if *t == RosyType::RE() => Some(RosyType::RE()),
        t if *t == RosyType::ST() => Some(RosyType::RE()),
        t if *t == RosyType::CM() => Some(RosyType::RE()),
        t if *t == RosyType::VE() => Some(RosyType::RE()),
        t if *t == RosyType::DA() => Some(RosyType::RE()),
        _ => None,
    }
}

/// Trait for converting Rosy data types to real (RE).
pub trait RosyREConvert {
    fn rosy_re_convert(&self) -> anyhow::Result<RE>;
}

/// RE -> RE identity
impl RosyREConvert for RE {
    fn rosy_re_convert(&self) -> anyhow::Result<RE> {
        Ok(*self)
    }
}

/// ST -> RE: the number in the text, with a Fortran `D` exponent allowed
/// (RE('1D3') is 1000). Text that isn't a number gives 0, like COSY
/// (RE('ABC') is 0); it used to abort with `invalid float literal`
/// (rosy-team/rosy#123 finding 15).
impl RosyREConvert for ST {
    fn rosy_re_convert(&self) -> anyhow::Result<RE> {
        Ok(crate::rosy_parse_real(self).unwrap_or_else(|| {
            crate::strict::lossy(|| format!("string {self:?} read as the number 0"));
            0.0
        }))
    }
}

/// CM -> RE (real part)
impl RosyREConvert for CM {
    fn rosy_re_convert(&self) -> anyhow::Result<RE> {
        Ok(self.re)
    }
}

/// VE -> RE (average)
impl RosyREConvert for VE {
    fn rosy_re_convert(&self) -> anyhow::Result<RE> {
        if self.is_empty() {
            anyhow::bail!("RE() called on empty vector");
        }
        Ok(self.iter().sum::<f64>() / self.len() as f64)
    }
}

/// DA -> RE (constant part)
impl RosyREConvert for DA {
    fn rosy_re_convert(&self) -> anyhow::Result<RE> {
        Ok(self.constant_part())
    }
}
