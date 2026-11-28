use crate::RosyType;
use crate::core::display::{RosyDisplay, display_non_finite, display_re};
use crate::core::recst::fortran_g;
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
    /// drops the sign column (`WRITE` keeps that column, matching COSY), a
    /// logical is 5 columns and a CM has no leading blank. COSY's ST takes
    /// only RE, ST, LO and CM: a VE, DA or CD stops the program with
    /// `$$$ ERROR IN FUNCTION ST, ARGUMENT HAS WRONG TYPE: <type>`.
    fn rosy_st(self) -> anyhow::Result<String>
    where
        Self: Sized,
    {
        Ok(self.rosy_to_string())
    }

    /// The text `WRITE` prints for one argument (one line). Same as
    /// [`rosy_to_string`] except for a real and a logical, which `WRITE`
    /// writes in COSY's fixed fields (24 and 7 columns), trailing blanks
    /// included.
    fn rosy_write_text(self) -> String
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

    fn rosy_st(self) -> anyhow::Result<String> {
        // COSY's ST is G23.16E3 without the 1X: 23 columns for a NaN.
        if let Some(text) = display_non_finite(*self, 23) {
            return Ok(text);
        }
        let s = display_re(*self, 16, 4, 0);
        // `0` keeps the sign column (` 0.000...`). A positive number in
        // exponent form (below 1, or from 1E16 up) does not: COSY prints
        // `0.1000...`, not ` 0.1000...`, since that form fills all 23 columns.
        Ok(if *self > 0.0 {
            s.strip_prefix(" 0.")
                .map(|rest| format!("0.{rest}"))
                .unwrap_or(s)
        } else {
            s
        })
    }

    fn rosy_write_text(self) -> String {
        // COSY's WRITE writes a real as Fortran (1X,G23.16E3): one blank,
        // then the 23-column G field, which right-justifies the number in
        // F18.d and follows it with 5 blanks, or uses E23.16E3. So
        // `  1.500000000000000     `, ` -1.500000000000000     `,
        // ` -.5000000000000000     `, ` -.1000000000000000E+017`, and NaN
        // right-justified in 24 columns: the same bytes on screen and in a
        // file (rosy-team/rosy#123 finding 16).
        format!(" {}", fortran_g(*self, 23, 16, Some(3)))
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

    fn rosy_st(self) -> anyhow::Result<String> {
        // COSY's ST of a logical is 5 columns: `TRUE `, `FALSE`.
        Ok(format!("{:<5}", self.rosy_display()))
    }

    fn rosy_write_text(self) -> String {
        // COSY's WRITE gives a logical 7 columns: ` TRUE  `, ` FALSE `.
        format!(" {:<6}", self.rosy_display())
    }
}

/// COSY's error for ST of a type it does not convert (Intel COSY 10.2:
/// `$$$ ERROR IN FUNCTION ST    , ARGUMENT HAS WRONG TYPE: DA`).
pub(crate) fn st_wrong_type(kind: &str) -> anyhow::Error {
    anyhow::anyhow!("$$$ ERROR IN FUNCTION ST, ARGUMENT HAS WRONG TYPE: {kind}")
}

/// Convert vectors to strings
impl RosyST for &VE {
    fn rosy_to_string(self) -> String {
        self.rosy_display()
    }

    fn rosy_st(self) -> anyhow::Result<String> {
        Err(st_wrong_type("VE"))
    }
}

/// Convert complex numbers to strings
impl RosyST for &CM {
    fn rosy_to_string(self) -> String {
        self.rosy_display()
    }

    fn rosy_st(self) -> anyhow::Result<String> {
        // WRITE's text without its leading blank: `(  1.00000000     ,-0.250000000     )`.
        let text = self.rosy_display();
        Ok(text.strip_prefix(' ').map(str::to_string).unwrap_or(text))
    }
}

/// Convert Differential Algebra (DA) to strings
impl RosyST for &DA {
    fn rosy_to_string(self) -> String {
        self.rosy_display()
    }

    fn rosy_st(self) -> anyhow::Result<String> {
        Err(st_wrong_type("DA"))
    }
}

/// Convert Complex Differential Algebra (CD) to strings
impl RosyST for &CD {
    fn rosy_to_string(self) -> String {
        self.rosy_display()
    }

    fn rosy_st(self) -> anyhow::Result<String> {
        Err(st_wrong_type("CD"))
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

    /// WRITE's text of a real and a logical: Intel COSY 10.2's bytes (probes
    /// fx_misc_wre, fx_misc_wre2, fx_misc_layout; rosy-team/rosy#123 finding
    /// 16). ST and string conversion keep their own text.
    #[test]
    fn write_text_is_cosys_field() {
        let cases: &[(f64, &str)] = &[
            (1.5, "  1.500000000000000     "),
            (-1.5, " -1.500000000000000     "),
            (0.0, "  0.000000000000000     "),
            (-0.0, "  0.000000000000000     "),
            (0.5, " 0.5000000000000000     "),
            (-0.5, " -.5000000000000000     "),
            (0.1, " 0.1000000000000000     "),
            (-0.09999999999999998, " -.1000000000000000     "),
            (1e-5, " 0.1000000000000000E-004"),
            (-1e-5, " -.1000000000000000E-004"),
            (9999999999999998.0, "  9999999999999998.     "),
            (-9999999999999998.0, " -9999999999999998.     "),
            (1e16, " 0.1000000000000000E+017"),
            (-1.5e16, " -.1500000000000000E+017"),
            (1e100, " 0.1000000000000000E+101"),
            (f64::MAX, " 0.1797693134862316E+309"),
            (-4.9e-324, " -.4940656458412465E-323"),
            (123456.789, "  123456.7890000000     "),
            (f64::NAN, "                     NaN"),
            (f64::NEG_INFINITY, "               -Infinity"),
            (f64::INFINITY, "                Infinity"),
        ];
        for (x, want) in cases {
            assert_eq!(x.rosy_write_text(), *want, "WRITE of {x:e}");
            let any = crate::RosyValue::RE(*x);
            assert_eq!((&any).rosy_write_text(), *want, "WRITE of ANY {x:e}");
        }
        assert_eq!(true.rosy_write_text(), " TRUE  ");
        assert_eq!(false.rosy_write_text(), " FALSE ");
        assert_eq!((&crate::RosyValue::LO(false)).rosy_write_text(), " FALSE ");
        // Other kinds and the other conversions are unchanged.
        assert_eq!("ab".to_string().rosy_write_text(), "ab");
        assert_eq!((&1.5).rosy_to_string(), " 1.500000000000000");
        assert_eq!(true.rosy_to_string(), "TRUE");
    }
}
