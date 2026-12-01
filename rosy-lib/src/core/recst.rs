/// Converts a real number to a string using a Fortran-style format specifier.
///
/// Supports common Fortran format descriptors:
/// - `F w.d` — fixed-point, width `w`, `d` decimal places
/// - `E w.d` — scientific notation
/// - `D w.d` — scientific notation, exponent letter D
/// - `G w.d` — general (fixed or scientific depending on value)
/// - `I w`   — integer format
/// - `A`     — string (pass-through for the number as default string)
///
/// The format string may be enclosed in parentheses, e.g. `"(F10.3)"`.
pub fn rosy_recst(value: impl crate::IntoF64, format: impl crate::RecstFmt) -> String {
    let value = value.into_f64();
    let format = format.recst_fmt();
    let fmt = format.trim();
    // Strip optional outer parentheses
    let fmt = if fmt.starts_with('(') && fmt.ends_with(')') {
        &fmt[1..fmt.len() - 1]
    } else {
        fmt
    };
    let fmt = fmt.trim();

    // Parse format descriptor
    let upper = fmt.to_uppercase();

    if upper.starts_with('D') {
        // Fortran Dw.d, same layout as E but the exponent letter is D.
        // MFFLD slices these fields by column, so the width has to be exact.
        parse_d_format(&upper[1..], value)
    } else if upper.starts_with('F') {
        // Fixed-point: Fw.d
        parse_f_format(&upper[1..], value)
    } else if upper.starts_with('E') {
        // Scientific: Ew.d
        parse_e_format(&upper[1..], value)
    } else if upper.starts_with('G') {
        // General: Gw.d
        parse_g_format(&upper[1..], value)
    } else if upper.starts_with('I') {
        // Integer: Iw
        parse_i_format(&upper[1..], value)
    } else if upper.starts_with('A') {
        // String: just format as default
        format!("{}", value)
    } else {
        // Fallback: default Rust formatting
        format!("{}", value)
    }
}

fn parse_width_decimals(spec: &str) -> (usize, usize) {
    let parts: Vec<&str> = spec.split('.').collect();
    let width = parts
        .first()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let decimals = parts
        .get(1)
        .and_then(|s| s.trim().parse::<usize>().ok())
        .unwrap_or(6);
    (width, decimals)
}

fn parse_f_format(spec: &str, value: f64) -> String {
    let (width, decimals) = parse_width_decimals(spec);
    // Intel Fortran writes negative zero without its sign (`0.0000`), and a
    // NaN or infinity as its name right-justified in the field.
    let value = if value == 0.0 { 0.0 } else { value };
    if let Some(text) = non_finite_text(value) {
        return format!("{text:>width$}");
    }
    if width > 0 {
        format!(
            "{:>width$.decimals$}",
            value,
            width = width,
            decimals = decimals
        )
    } else {
        format!("{:.decimals$}", value, decimals = decimals)
    }
}

fn parse_d_format(spec: &str, value: f64) -> String {
    let (width, decimals) = parse_width_decimals(spec);
    // Dw.d is Ew.d with the exponent letter D (Intel Fortran, and COSY's
    // RECST, which keeps the field up to its last non-blank). The mantissa
    // has to stay in [0.1, 1): splitting with log10 prints `1.000000000D+00`
    // for 0.9999999996, where COSY writes `0.100000000D+01`.
    fortran_exp(value, width, decimals, None, 'D')
        .trim_end()
        .to_string()
}

// COSY's RECST hands E and G formats to Fortran (`WRITE(C,FORM) A`, in
// REWSTO) and keeps the text up to its last non-blank (ILAST), so these follow
// Intel Fortran's E and G editing, with trailing blanks dropped.
fn parse_e_format(spec: &str, value: f64) -> String {
    let (width, decimals, exp_digits) = parse_width_decimals_exp(spec);
    fortran_e(value, width, decimals, exp_digits)
        .trim_end()
        .to_string()
}

/// Fortran `Ew.d` / `Ew.dEe`. See [`fortran_exp`].
pub(crate) fn fortran_e(value: f64, width: usize, d: usize, exp_digits: Option<usize>) -> String {
    fortran_exp(value, width, d, exp_digits, 'E')
}

fn parse_g_format(spec: &str, value: f64) -> String {
    let (width, decimals, exp_digits) = parse_width_decimals_exp(spec);
    fortran_g(value, width, decimals, exp_digits)
        .trim_end()
        .to_string()
}

/// `w.d` or `w.dEe` (COSY's RECST accepts both, e.g. `(E12.4E2)`): width,
/// decimals and the number of exponent digits, if given.
fn parse_width_decimals_exp(spec: &str) -> (usize, usize, Option<usize>) {
    let (wd, e) = match spec.split_once('E') {
        Some((wd, e)) => (wd, e.trim().parse::<usize>().ok()),
        None => (spec, None),
    };
    let (width, decimals) = parse_width_decimals(wd);
    (width, decimals, e)
}

/// The text Intel Fortran writes for a value that is not a finite number.
pub(crate) fn non_finite_text(x: f64) -> Option<&'static str> {
    if x.is_nan() {
        Some("NaN")
    } else if x.is_infinite() {
        Some(if x == f64::INFINITY {
            "Infinity"
        } else {
            "-Infinity"
        })
    } else {
        None
    }
}

/// Fits `body` (sign included) into a field of `width` columns the way
/// Fortran does: right-justified, dropping the optional `0` before the point
/// when the field is one column short, and all asterisks when it still does
/// not fit.
fn fit_field(negative: bool, body: &str, width: usize) -> String {
    let sign = if negative { "-" } else { "" };
    let mut text = format!("{sign}{body}");
    if text.len() > width && body.starts_with("0.") {
        text = format!("{sign}{}", &body[1..]);
    }
    if text.len() > width {
        "*".repeat(width)
    } else {
        format!("{text:>width$}")
    }
}

/// Fortran `Ew.d` (`exp_digits` = None) or `Ew.dEe` editing, as Intel writes
/// it: `0.ddddE+xx` with the mantissa in [0.1, 1). `letter` is `E` or `D`
/// (Dw.d is the same layout). Without `Ee`, an exponent from 100 on drops
/// the letter (`0.1000+121`); with `Ee`, an exponent that needs more than
/// `e` digits fills the field with asterisks. Negative zero has no sign.
fn fortran_exp(
    value: f64,
    width: usize,
    d: usize,
    exp_digits: Option<usize>,
    letter: char,
) -> String {
    if let Some(text) = non_finite_text(value) {
        return format!("{text:>width$}");
    }
    let abs = value.abs();
    let (digits, exp) = if abs == 0.0 || d == 0 {
        ("0".repeat(d), 0i32)
    } else {
        // `{:e}` rounds the decimal expansion correctly, so a mantissa that
        // rounds up to 10 already carries into the exponent here.
        let rendered = format!("{:.*e}", d - 1, abs);
        let (mant, e) = rendered.split_once('e').unwrap_or(("0", "0"));
        let digits: String = mant.chars().filter(|c| *c != '.').collect();
        (digits, e.parse::<i32>().unwrap_or(0) + 1)
    };
    let sign = if exp < 0 { '-' } else { '+' };
    let mag = exp.unsigned_abs();
    let exp_field = match exp_digits {
        Some(e)
            if 10u64
                .checked_pow(e as u32)
                .is_none_or(|limit| u64::from(mag) < limit) =>
        {
            format!("{letter}{sign}{mag:0e$}")
        }
        Some(_) => return "*".repeat(width),
        None if mag <= 99 => format!("{letter}{sign}{mag:02}"),
        // A double's decimal exponent is at most 309 (and -323 for the
        // smallest subnormal), so three digits always suffice.
        None => format!("{sign}{mag:03}"),
    };
    fit_field(value < 0.0, &format!("0.{digits}{exp_field}"), width)
}

/// Fortran `Gw.d` / `Gw.dEe` editing, as Intel writes it (checked against
/// Intel COSY 10.2 at every decade boundary, rosy-team/rosy#123 finding 16):
/// fixed form `F(w-n).(d-s)` followed by `n` blanks (n = e+2, or 4), where
/// `s` is the number of integer digits of the value rounded to `d` decimal
/// places (0 below 1, 1 for zero); exponent form `Ew.d[Ee]` when that rounded
/// value is below 0.1 or has more than `d` integer digits. So 0.99999999
/// prints as `1.000000` and 9.99999991 as `10.000000` with `G14.7`.
pub(crate) fn fortran_g(value: f64, width: usize, d: usize, exp_digits: Option<usize>) -> String {
    if let Some(text) = non_finite_text(value) {
        return format!("{text:>width$}");
    }
    let n = exp_digits.map_or(4, |e| e + 2);
    let abs = value.abs();
    let int_digits = if d == 0 {
        None
    } else if abs == 0.0 {
        Some(1)
    } else if abs >= 10f64.powi(d as i32) {
        None
    } else {
        let rounded = format!("{abs:.d$}");
        let int_part = rounded.split('.').next().unwrap_or("");
        if int_part == "0" {
            // Rounded below 0.1: exponent form.
            (rounded.as_bytes().get(2) != Some(&b'0')).then_some(0)
        } else {
            Some(int_part.len()).filter(|s| *s <= d)
        }
    };
    let Some(s) = int_digits else {
        return fortran_e(value, width, d, exp_digits);
    };
    let decimals = d - s;
    let mut body = format!("{abs:.decimals$}");
    if decimals == 0 {
        body.push('.');
    }
    let fixed = fit_field(value < 0.0, &body, width.saturating_sub(n));
    if fixed.starts_with('*') {
        return "*".repeat(width);
    }
    format!("{fixed}{}", " ".repeat(n))
}

fn parse_i_format(spec: &str, value: f64) -> String {
    let width = spec.trim().parse::<usize>().unwrap_or(0);
    let int_val = value as i64;
    if width > 0 {
        format!("{:>width$}", int_val, width = width)
    } else {
        format!("{}", int_val)
    }
}

#[cfg(test)]
mod tests {
    use super::rosy_recst;

    /// Dw.d keeps the mantissa in [0.1, 1) and carries a round-up into the
    /// exponent. From 100 on, the letter is dropped, as in Ew.d. Intel COSY
    /// 10.2, D16.9 (statements/core/recst_d.fox, and a second probe for the
    /// negative value, zero, and the exponents past 99).
    #[test]
    fn d_format_carries_a_rounded_mantissa() {
        let field = |x| rosy_recst(x, "(D16.9)");
        assert_eq!(field(1.0), " 0.100000000D+01");
        assert_eq!(field(0.1), " 0.100000000D+00");
        assert_eq!(field(0.0), " 0.000000000D+00");
        assert_eq!(field(0.9999999996), " 0.100000000D+01");
        assert_eq!(field(-0.9999999996), "-0.100000000D+01");
        assert_eq!(field(999.99999996), " 0.100000000D+04");
        assert_eq!(field(1e-10), " 0.100000000D-09");
        assert_eq!(field(1e99), " 0.100000000+100");
        assert_eq!(field(1e100), " 0.100000000+101");
    }
}
