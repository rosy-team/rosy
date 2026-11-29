//! Unary minus.
//!
//! COSY negates as a product with -1, so the sign of a zero flips: `-Z` of
//! the real 0 is -0, and so are the zero parts of a complex number and the
//! zero entries of a vector (Intel COSY 10.2: `IMAG(LOG(CM(-1&W)))` is -pi
//! for W = -Z). A DA or CD stores no zero coefficients, so those stay +0.
//! Rosy computed `0 - x`, which gives +0 for every zero
//! (rosy-team/rosy#123 finding 60).

use anyhow::Result;

use crate::{CD, CM, DA, RosyValue, VE};

/// A typed real is negated by the transpiler itself (`(-x)`), and a real in
/// a cell in place below, so there is no impl for RE.
pub trait RosyNeg {
    type Output;
    fn rosy_neg(&self) -> Result<Self::Output>;
}

impl RosyNeg for CM {
    type Output = CM;
    fn rosy_neg(&self) -> Result<CM> {
        Ok(-*self)
    }
}

impl RosyNeg for VE {
    type Output = VE;
    fn rosy_neg(&self) -> Result<VE> {
        Ok(self.iter().map(|x| -x).collect())
    }
}

/// `0 - x`: a zero coefficient stays +0, as in COSY, which drops it.
/// A product with -1 as for reals (DAMRE / CDMCM): every term's size is
/// kept, so a term is dropped only below DAEPS and a constant exactly at
/// DAEPS stays, which `0-X` (RESDA, a DA + real) drops; nothing is cut at
/// DANOT (Intel COSY 10.2, construct case da_copy_daeps.fox).
impl RosyNeg for DA {
    type Output = DA;
    fn rosy_neg(&self) -> Result<DA> {
        self * -1.0
    }
}

impl RosyNeg for CD {
    type Output = CD;
    fn rosy_neg(&self) -> Result<CD> {
        self * num_complex::Complex64::new(-1.0, 0.0)
    }
}

impl RosyNeg for RosyValue {
    type Output = RosyValue;
    fn rosy_neg(&self) -> Result<RosyValue> {
        match self {
            RosyValue::RE(x) => Ok(RosyValue::RE(-x)),
            RosyValue::CM(c) => Ok(RosyValue::CM(-c)),
            RosyValue::VE(v) => Ok(RosyValue::VE(v.rosy_neg()?)),
            RosyValue::DA(d) => Ok(RosyValue::DA(d.rosy_neg()?)),
            RosyValue::CD(d) => Ok(RosyValue::CD(d.rosy_neg()?)),
            // A vector in a cell is a list of reals; anything else in a list
            // (series) takes the subtraction, as before.
            RosyValue::Arr(items) if items.iter().all(|x| matches!(x, RosyValue::RE(_))) => {
                Ok(RosyValue::VE(items.iter().map(|x| -x.as_f64()).collect()))
            }
            other => crate::rosy_dyn_binary(crate::BinaryOp::Sub, &RosyValue::RE(0.0), other),
        }
    }
}

/// `-A` of a whole array. COSY negates as a product with -1, and its `*`
/// takes no array: Intel COSY 10.2 stops with "$$$ ERROR IN OPERATOR *,
/// RIGHT ARGUMENT HAS WRONG TYPE:" for an array of reals, vectors, complex
/// numbers or DAs alike (probes fx_conv_neg_re/ve/cm/da.fox). Rosy's
/// generated code didn't compile for CM, VE, DA or CD arrays (and an
/// array of reals of rank 1 was negated as if it were a vector).
pub fn rosy_neg_array<T>(_array: &T) -> Result<T> {
    anyhow::bail!("$$$ ERROR IN OPERATOR *, RIGHT ARGUMENT HAS WRONG TYPE:")
}
