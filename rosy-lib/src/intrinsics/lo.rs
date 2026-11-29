use crate::RosyType;
use crate::{LO, RE};

pub fn get_return_type(input: &RosyType) -> Option<RosyType> {
    match input {
        t if *t == RosyType::RE() => Some(RosyType::LO()),
        t if *t == RosyType::LO() => Some(RosyType::LO()),
        _ => None,
    }
}

/// LO(x): a logical from a real or a logical.
pub trait RosyLO {
    fn rosy_to_logical(self) -> anyhow::Result<LO>;
}

/// COSY's LO takes only 1 (TRUE) and 0 (FALSE) and stops on any other real
/// (Intel COSY 10.2, probes fx_conv_ve2/lo2.fox: LO(0.5) and LO(3) give
/// "$$$ ERROR IN LO, ARGUMENT HAS TO BE 1 (TRUE) OR 0 (FALSE)."; -0 is
/// FALSE). Rosy gave TRUE for every nonzero real.
impl RosyLO for &RE {
    fn rosy_to_logical(self) -> anyhow::Result<LO> {
        if *self == 1.0 {
            Ok(true)
        } else if *self == 0.0 {
            Ok(false)
        } else {
            anyhow::bail!("$$$ ERROR IN LO, ARGUMENT HAS TO BE 1 (TRUE) OR 0 (FALSE).")
        }
    }
}

/// A logical stays as it is.
impl RosyLO for &LO {
    fn rosy_to_logical(self) -> anyhow::Result<LO> {
        Ok(*self)
    }
}
