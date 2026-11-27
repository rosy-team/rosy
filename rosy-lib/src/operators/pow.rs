//! Power/exponentiation operator for Rosy types.
//!
//! This module provides the `RosyPow` trait and implementations for all
//! supported type combinations. The compatibility rules are defined in the
//! `POW_REGISTRY` constant below.
//!
//! # Type Compatibility
//!
//! According to COSY INFINITY manual:
//! - RE ^ RE -> RE
//! - VE ^ RE -> VE (component-wise)

use crate::core::polval::{cd_powi, da_powi};
use crate::{CD, DA, RE, VE};
use crate::{RosyBaseType, RosyType};
use anyhow::Result;

pub fn get_return_type(lhs: &RosyType, rhs: &RosyType) -> Option<RosyType> {
    match crate::operators::dim0(lhs, rhs)? {
        (RosyBaseType::RE, RosyBaseType::RE) => Some(RosyType::RE()),
        (RosyBaseType::VE, RosyBaseType::RE) => Some(RosyType::VE()),
        (RosyBaseType::DA, RosyBaseType::RE) => Some(RosyType::DA()),
        (RosyBaseType::CD, RosyBaseType::RE) => Some(RosyType::CD()),
        _ => None,
    }
}

pub trait RosyPow<Rhs = Self> {
    type Output;
    fn rosy_pow(self, rhs: Rhs) -> Result<Self::Output>;
}

// RE ^ RE. COSY's real power matches libm `pow`, including whole-number
// exponents. `powi` is a different rounding and drifts values like `10^(-23)`.
impl RosyPow<&RE> for &RE {
    type Output = RE;
    fn rosy_pow(self, rhs: &RE) -> Result<Self::Output> {
        Ok(self.powf(*rhs))
    }
}

// VE ^ RE (componentwise)
impl RosyPow<&RE> for &VE {
    type Output = VE;
    fn rosy_pow(self, rhs: &RE) -> Result<Self::Output> {
        Ok(self.iter().map(|x| x.powf(*rhs)).collect())
    }
}

/// The exponent of a DA or CD power as a whole number.
///
/// COSY rejects `DA ^ RE` altogether (`$$$ ERROR IN OPERATOR ^, LEFT
/// ARGUMENT HAS WRONG TYPE: DA`); Rosy keeps it for whole exponents
/// 0..=255, computed by repeated multiplication. Anything else is an error:
/// `x as u8` used to turn -1 and 0.5 into 0 (giving the constant 1) and 300
/// into 255 (rosy-team/rosy#123 finding 5).
fn whole_exponent(rhs: RE, lhs: &str) -> Result<u8> {
    if rhs.fract() != 0.0 || !(0.0..=255.0).contains(&rhs) {
        anyhow::bail!(
            "{lhs} ^ {rhs}: the exponent of a {lhs} power must be a whole number from 0 to 255 \
             (COSY has no {lhs} ^ RE; for other powers use EXP(r*LOG(x)) or SQRT)"
        );
    }
    Ok(rhs as u8)
}

// DA ^ RE (repeated squaring via da_powi)
impl RosyPow<&RE> for &DA {
    type Output = DA;
    fn rosy_pow(self, rhs: &RE) -> Result<Self::Output> {
        da_powi(self, whole_exponent(*rhs, "DA")?)
    }
}

// CD ^ RE (repeated squaring via cd_powi)
impl RosyPow<&RE> for &CD {
    type Output = CD;
    fn rosy_pow(self, rhs: &RE) -> Result<Self::Output> {
        cd_powi(self, whole_exponent(*rhs, "CD")?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_exponents_pass_through() {
        assert_eq!(whole_exponent(0.0, "DA").unwrap(), 0);
        assert_eq!(whole_exponent(-0.0, "DA").unwrap(), 0);
        assert_eq!(whole_exponent(3.0, "DA").unwrap(), 3);
        assert_eq!(whole_exponent(255.0, "DA").unwrap(), 255);
    }

    #[test]
    fn other_exponents_are_errors() {
        for e in [
            -1.0,
            -0.5,
            0.5,
            2.0000001,
            255.5,
            256.0,
            300.0,
            f64::NAN,
            f64::INFINITY,
        ] {
            let msg = whole_exponent(e, "CD").unwrap_err().to_string();
            assert!(
                msg.contains("must be a whole number from 0 to 255"),
                "{e}: {msg}"
            );
        }
    }
}
