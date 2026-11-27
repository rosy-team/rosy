use std::collections::HashSet;

use anyhow::{Context, Result};

use crate::RosyType;

pub fn can_be_obtained(input: &RosyType) -> bool {
    let registry: HashSet<_> = HashSet::from([
        RosyType::RE(),
        RosyType::ST(),
        RosyType::LO(),
        RosyType::VE(),
        RosyType::ANY(),
    ]);
    registry.contains(input)
}
pub fn from_stdin<T: RosyFromST>() -> Result<T> {
    let mut input = String::new();
    std::io::stdin()
        .read_line(&mut input)
        .context("Failed to read line from stdin!")?;
    let input = input.trim_end().to_string();
    T::rosy_from_st(input)
}

pub trait RosyFromST {
    fn rosy_from_st(st: String) -> Result<Self>
    where
        Self: Sized;

    /// What a READ at the end of a file gives. COSY gives the string '' and
    /// goes on; a destination that can't hold a string stops the program.
    fn rosy_at_end_of_file() -> Result<Self>
    where
        Self: Sized,
    {
        anyhow::bail!("End of file reached (COSY reads '' there, which this variable can't hold)")
    }
}

/// Parse a single COSY-format float token.
/// Handles Fortran G-format quirks:
///   - Leading/trailing whitespace
///   - `-.NNNN` (no leading zero before dot)
///   - `0.NNNN` prefix
///   - `E` exponent notation like `E-06`, `E+03`
fn parse_cosy_float(token: &str) -> Result<f64> {
    let s = token.trim().replace(['D', 'd'], "E");
    if s.is_empty() {
        return Ok(0.0);
    }
    // Rust's f64 parser can handle most cases, but not `-.NNNN`
    // (missing the zero before the dot). Insert it.
    let normalized = if s.starts_with("-.") {
        format!("-0.{}", &s[2..])
    } else if s.starts_with(".") {
        format!("0.{}", &s[1..])
    } else {
        s.to_string()
    };
    normalized.parse::<f64>().with_context(|| {
        format!(
            "Failed to parse COSY float '{}' (normalized: '{}')",
            token.trim(),
            normalized
        )
    })
}

/// What COSY's `READ` makes of one line (manual 3.5): a real when the text
/// is a legal format-free number, otherwise `None` (COSY stores the line as
/// a string). Checked against Intel COSY 10.2: an empty line is 0; `1 2`,
/// `7, 8`, `7/8`, `1E5X`, `T` and `abc` are strings; `7,8` and `7,` are 7
/// (a comma ends the number, as in a Fortran list-directed read) and `,7` is
/// 0; `1D3`, `1e3` and `1+3` are 1000; `-.5`, `3.`, `+3` and `NaN` parse.
pub fn cosy_read_number(line: &str) -> Option<f64> {
    let text = line.trim();
    if text.chars().any(char::is_whitespace) {
        return None;
    }
    let head = text.split(',').next().unwrap_or("");
    if head.is_empty() {
        return Some(0.0);
    }
    // Fortran also reads an exponent without its letter: `1+3` is 1E+3.
    let mut normalized = String::with_capacity(head.len() + 1);
    let mut prev: Option<char> = None;
    for c in head.chars() {
        let c = if matches!(c, 'D' | 'd') { 'E' } else { c };
        if matches!(c, '+' | '-') && prev.is_some_and(|p| p.is_ascii_digit() || p == '.') {
            normalized.push('E');
        }
        normalized.push(c);
        prev = Some(c);
    }
    parse_cosy_float(&normalized).ok()
}

impl RosyFromST for f64 {
    fn rosy_from_st(st: String) -> Result<Self> {
        // COSY would store a line that is not a number as a string. A real
        // cell can't hold one, so say so instead of keeping a part of it.
        cosy_read_number(&st).ok_or_else(|| {
            anyhow::anyhow!(
                "Failed to parse `ST` to `RE`: {:?} is not a number (COSY would read it as a string)",
                st
            )
        })
    }
}

impl RosyFromST for String {
    fn rosy_from_st(st: String) -> Result<Self> {
        Ok(st)
    }
    fn rosy_at_end_of_file() -> Result<Self> {
        Ok(String::new())
    }
}

impl RosyFromST for bool {
    fn rosy_from_st(st: String) -> Result<Self> {
        match st.trim() {
            "TRUE" => Ok(true),
            "FALSE" => Ok(false),
            _ => Err(anyhow::anyhow!("Failed to parse `ST` to `LO`!")),
        }
    }
}

impl RosyFromST for crate::RosyValue {
    fn rosy_at_end_of_file() -> Result<Self> {
        Ok(crate::RosyValue::ST(String::new()))
    }
    fn rosy_from_st(st: String) -> Result<Self> {
        // A legal number is a real; anything else, including a line of
        // several numbers (PARSETEXT splits a positions line later), is the
        // whole line as a string.
        Ok(match cosy_read_number(&st) {
            Some(x) => crate::RosyValue::RE(x),
            None => crate::RosyValue::ST(st),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_read_keeps_a_multi_number_line_as_text() {
        let line = "1.61001e-03 -1.38884e-03 -2.52247e-04".to_string();
        let value = crate::RosyValue::rosy_from_st(line.clone()).unwrap();
        match value {
            crate::RosyValue::ST(text) => assert_eq!(text, line),
            other => panic!("expected ST, got {}", other.kind_name()),
        }
        // COSY makes that line a string; a real cell can't take it.
        assert!(f64::rosy_from_st(line).is_err());
    }

    #[test]
    fn any_read_keeps_a_single_number_as_real() {
        let value = crate::RosyValue::rosy_from_st("50000".to_string()).unwrap();
        match value {
            crate::RosyValue::RE(x) => assert!((x - 50000.0).abs() < 1e-9),
            other => panic!("expected RE, got {}", other.kind_name()),
        }
        let header = crate::RosyValue::rosy_from_st("MFFLD header".to_string()).unwrap();
        assert!(matches!(header, crate::RosyValue::ST(_)));
    }

    /// Lines and what Intel COSY 10.2 `READ` made of them (probe
    /// fx_typing_read.fox, rosy-team/rosy#123 finding 21).
    #[test]
    fn read_follows_cosy_number_rule() {
        let real = |s: &str| match crate::RosyValue::rosy_from_st(s.to_string()).unwrap() {
            crate::RosyValue::RE(x) => Some(x),
            _ => None,
        };
        assert_eq!(real("3.25"), Some(3.25));
        assert_eq!(real("42"), Some(42.0));
        assert_eq!(real("1D3"), Some(1000.0));
        assert_eq!(real("-.5"), Some(-0.5));
        assert_eq!(real("  3.5  "), Some(3.5));
        assert_eq!(real("7,8"), Some(7.0));
        assert_eq!(real("7,"), Some(7.0));
        assert_eq!(real(",7"), Some(0.0));
        assert_eq!(real(""), Some(0.0));
        assert_eq!(real("1+3"), Some(1000.0));
        assert_eq!(real("+3"), Some(3.0));
        assert_eq!(real("3."), Some(3.0));
        assert_eq!(real("1e3"), Some(1000.0));
        assert_eq!(real(".5E-1"), Some(0.05));
        assert_eq!(real("2 "), Some(2.0));
        for text in ["1 2", "abc", "7, 8", "7/8", "T", "1E5X"] {
            assert_eq!(real(text), None, "{text:?} is a string in COSY");
        }
        assert!(f64::rosy_from_st("abc".to_string()).is_err());
        assert_eq!(f64::rosy_from_st("7,8".to_string()).unwrap(), 7.0);
    }
}

impl RosyFromST for Vec<f64> {
    fn rosy_from_st(st: String) -> Result<Self> {
        // Parse whitespace-separated COSY-format floats from a single line
        let trimmed = st.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        trimmed
            .split_whitespace()
            .map(|token| parse_cosy_float(token))
            .collect::<Result<Vec<f64>>>()
            .context("Failed to parse `ST` to `VE`!")
    }
}
