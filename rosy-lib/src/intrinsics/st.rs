use crate::RosyType;
use crate::core::display::{RosyDisplay, display_non_finite, display_re};
use crate::{CD, CM, DA, LO, RE, ST, VE};

pub fn get_return_type(input: &RosyType) -> Option<RosyType> {
    match input {
        t if *t == RosyType::RE() => Some(RosyType::ST()),
        t if *t == RosyType::ST() => Some(RosyType::ST()),
        t if *t == RosyType::LO() => Some(RosyType::ST()),
        t if *t == RosyType::CM() => Some(RosyType::ST()),
        t if *t == RosyType::VE() => Some(RosyType::ST()),
        t if *t == RosyType::DA() => Some(RosyType::ST()),
        t if *t == RosyType::CD() => Some(RosyType::ST()),
        _ => None,
    }
}

/// Trait for converting Rosy data types to strings
pub trait RosyST {
    fn rosy_to_string(self) -> String;

    /// `ST(x)`. Same text as [`rosy_to_string`] except a positive real below 1
    /// drops the sign column. `WRITE` keeps that column, matching COSY.
    fn rosy_st(self) -> String
    where
        Self: Sized,
    {
        self.rosy_to_string()
    }
}

/// Convert real numbers to strings.
///
/// COSY `ST` of a RE is the G-format body without the 4-column WRITE pad.
impl RosyST for &RE {
    fn rosy_to_string(self) -> String {
        // This is the text WRITE prints. COSY writes a real as 1X,G23.16E3,
        // so a NaN or infinity is right-justified in 24 columns.
        display_non_finite(*self, 24).unwrap_or_else(|| display_re(*self, 16, 4, 0))
    }

    fn rosy_st(self) -> String {
        // COSY's ST is G23.16E3 without the 1X: 23 columns for a NaN.
        if let Some(text) = display_non_finite(*self, 23) {
            return text;
        }
        let s = display_re(*self, 16, 4, 0);
        // `0` keeps the sign column (` 0.000...`). A positive number in
        // exponent form (below 1, or from 1E16 up) does not: COSY prints
        // `0.1000...`, not ` 0.1000...`, since that form fills all 23 columns.
        if *self > 0.0 {
            s.strip_prefix(" 0.")
                .map(|rest| format!("0.{rest}"))
                .unwrap_or(s)
        } else {
            s
        }
    }
}

/// Convert strings to strings (identity)
impl RosyST for &ST {
    fn rosy_to_string(self) -> String {
        self.rosy_display()
    }
}

/// Convert booleans to strings
impl RosyST for &LO {
    fn rosy_to_string(self) -> String {
        self.rosy_display()
    }
}

/// Convert vectors to strings
impl RosyST for &VE {
    fn rosy_to_string(self) -> String {
        self.rosy_display()
    }
}

/// Convert complex numbers to strings
impl RosyST for &CM {
    fn rosy_to_string(self) -> String {
        self.rosy_display()
    }
}

/// Convert Differential Algebra (DA) to strings
impl RosyST for &DA {
    fn rosy_to_string(self) -> String {
        self.rosy_display()
    }
}

/// Convert Complex Differential Algebra (CD) to strings
impl RosyST for &CD {
    fn rosy_to_string(self) -> String {
        self.rosy_display()
    }
}

#[cfg(test)]
mod tests {
    use super::RosyST;

    #[test]
    fn st_re_matches_cosy_length_without_write_pad() {
        let x = 42.0;
        let s = (&x).rosy_to_string();
        assert!(!s.ends_with(' '), "ST(RE) must not carry WRITE pad: {s:?}");
        assert_eq!(s.len(), 18, "got {s:?}");
    }
}
