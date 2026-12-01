use crate::RosyType;
use crate::{CM, RE, VE};

/// Get the return type of VE() for a given input type.
pub fn get_return_type(input: &RosyType) -> Option<RosyType> {
    match input {
        // COSY's VE of a real is that real (TYPE 1), not a one-element
        // vector (Intel COSY 10.2, probe fx_conv_ve.fox).
        t if *t == RosyType::RE() => Some(RosyType::RE()),
        t if *t == RosyType::CM() => Some(RosyType::VE()),
        t if *t == RosyType::VE() => Some(RosyType::VE()),
        _ => None,
    }
}

/// Trait for converting Rosy data types to vectors (VE).
pub trait RosyVEConvert {
    type Output;
    fn rosy_ve_convert(&self) -> anyhow::Result<Self::Output>;
}

/// RE -> RE: COSY's VE leaves a real as it is (`VE(3)` has TYPE 1).
impl RosyVEConvert for RE {
    type Output = RE;
    fn rosy_ve_convert(&self) -> anyhow::Result<RE> {
        Ok(*self)
    }
}

/// CM -> VE (two-vector of real, imaginary parts)
impl RosyVEConvert for CM {
    type Output = VE;
    fn rosy_ve_convert(&self) -> anyhow::Result<VE> {
        Ok(vec![self.re, self.im])
    }
}

/// VE -> VE identity
impl RosyVEConvert for VE {
    type Output = VE;
    fn rosy_ve_convert(&self) -> anyhow::Result<VE> {
        Ok(self.clone())
    }
}

/// A cell: a real stays a real, a complex number becomes its two parts,
/// a vector (or a list of reals) stays a vector.
impl RosyVEConvert for crate::RosyValue {
    type Output = crate::RosyValue;
    fn rosy_ve_convert(&self) -> anyhow::Result<crate::RosyValue> {
        Ok(match self {
            crate::RosyValue::RE(x) => crate::RosyValue::RE(*x),
            crate::RosyValue::CM(c) => crate::RosyValue::VE(c.rosy_ve_convert()?),
            other => crate::RosyValue::VE(other.clone().expect_ve()?),
        })
    }
}
