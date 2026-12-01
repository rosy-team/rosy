use crate::core::recst::{fortran_g, non_finite_text};
use crate::taylor::{MAX_VARS, cosy_display_rank, get_config, get_runtime};
use crate::{CD, CM, DA, LO, RE, ST, VE};

/// COSY's text for a zero DA (DAPRI), trailing blanks included.
const ALL_COMPONENTS_ZERO: &str = "     ALL COMPONENTS ZERO \n     ------------------- ";

/// COSY's text for a zero CD (CDPRI): three blanks, no dash line, and the
/// 38-blank line every CD listing ends with.
const CD_ALL_COMPONENTS_ZERO: &str =
    "   ALL COMPONENTS ZERO \n                                      ";

/// The line that ends every CD listing in COSY: 38 blanks.
const CD_END_LINE: &str = "                                      ";

/// One vector element as COSY writes it: Fortran `G14.7E3` (VEPRI in COSY's
/// dafox.f), so the sign stays on the digits, 0 is `0.000000`, 9999999 keeps
/// its point, and a mantissa that rounds up carries into the exponent.
fn display_ve_element(x: f64) -> String {
    fortran_g(x, 14, 7, Some(3))
}

/// Text of a real that is not a finite number, right-justified in `width`
/// columns, as Intel Fortran writes it in COSY's `G23.16E3`/`G17.9E3` fields.
/// `None` for a finite number.
pub(crate) fn display_non_finite(x: f64, width: usize) -> Option<String> {
    non_finite_text(x).map(|text| format!("{text:>width$}"))
}

pub(crate) fn display_re(
    num: RE,
    precision: usize,
    exponent_precision: usize,
    spaces: usize,
) -> String {
    if let Some(text) = non_finite_text(num) {
        // Callers pad this to their field; never let it reach the digit code,
        // which would print it as `0.`.
        return text.to_string();
    }
    // COSY's G format switches to the exponent form once the value has more
    // than `precision` integer digits: 1E16 is 0.1000000000000000E+017.
    let large = num.abs() >= 10f64.powi(precision as i32);
    if large || (num.abs() < 1f64 && num != 0f64) {
        // A value just under 0.1 still prints as `0.1000...` with no exponent
        // once it rounds at `precision` decimal places. COSY does that for the
        // beamlet radius ratio.
        let fixed = format!("{:.*}", precision, num.abs());
        let rounds_to_fixed = fixed.as_bytes().get(2).copied() == Some(b'1')
            || fixed
                .as_bytes()
                .get(2)
                .is_some_and(|c| *c != b'0' && fixed.starts_with("0."));
        if !large && rounds_to_fixed {
            let digits: String = fixed.chars().skip(2).take(precision).collect();
            let pad = " ".repeat(spaces);
            return if num.is_sign_positive() {
                format!(" 0.{digits}{pad}")
            } else {
                format!("-.{digits}{pad}")
            };
        }
        // Round to `precision` significant digits. Scaling by `10^exp` and
        // then formatting keeps a leftover ulp, so `5e-5` prints as
        // `0.4999...E-004` instead of `0.5000...E-004`.
        let prec_after = precision.saturating_sub(1);
        let rendered = format!("{:.*e}", prec_after, num.abs());
        let (mant, exp_s) = rendered.split_once('e').unwrap_or(("0", "0"));
        let exp: i32 = exp_s.parse().unwrap_or(0) + 1;
        let mut digits: String = mant.chars().filter(|c| *c != '.').collect();
        if digits.len() < precision {
            digits.extend(std::iter::repeat('0').take(precision - digits.len()));
        } else {
            digits.truncate(precision);
        }
        let exp_str = if exp != 0 {
            format!("E{exp:+0exponent_precision$}")
        } else {
            " ".repeat(spaces)
        };
        if num.is_sign_positive() {
            format!(" 0.{digits}{exp_str}")
        } else {
            format!("-.{digits}{exp_str}")
        }
    } else {
        // 16 significant digits, then put the point back. Scaling by a power of
        // ten first drops the digit that should round up, so 4697.1863934982566
        // stayed ...256 instead of ...257.
        let prec_after = precision.saturating_sub(1);
        let rendered = format!("{:.*e}", prec_after, num.abs());
        let (mant, exp_s) = rendered.split_once('e').unwrap_or(("0", "0"));
        let exp: i32 = exp_s.parse().unwrap_or(0);
        let digits: String = mant.chars().filter(|c| *c != '.').collect();
        let int_len = (exp + 1).max(0) as usize;
        let body = if int_len >= digits.len() {
            let mut s = digits;
            s.extend(std::iter::repeat('0').take(int_len - s.len()));
            s.push('.');
            s
        } else if int_len == 0 {
            format!("0.{digits}")
        } else {
            let (i, f) = digits.split_at(int_len);
            format!("{i}.{f}")
        };
        format!(
            "{}{body}{}",
            // `num < 0.0`, not the sign bit: COSY prints negative zero as 0.
            if num < 0.0 { "-" } else { " " },
            " ".repeat(spaces),
        )
    }
}
pub(crate) fn build_exp_str(exps: &[u8], num_vars: usize) -> String {
    exps[..num_vars.min(exps.len())]
        .iter()
        .enumerate()
        .fold(String::new(), |mut acc, (i, exp)| {
            if i % 2 == 0 {
                acc.push_str(&format!("{:>2}", exp));
            } else {
                acc.push_str(&format!("{:>2} ", exp));
            }
            acc
        })
}
pub trait RosyDisplay {
    fn rosy_display(self) -> String;
}
impl RosyDisplay for &RE {
    fn rosy_display(self) -> String {
        // COSY writes a real as 1X,G23.16E3: NaN fills 24 columns.
        display_non_finite(*self, 24).unwrap_or_else(|| display_re(*self, 16, 4, 4))
    }
}

impl RosyDisplay for &ST {
    fn rosy_display(self) -> String {
        self.to_string()
    }
}

impl RosyDisplay for &LO {
    fn rosy_display(self) -> String {
        if *self { "TRUE" } else { "FALSE" }.to_string()
    }
}

impl RosyDisplay for &CM {
    fn rosy_display(self) -> String {
        // COSY's WRITE: (1X,'(',G17.9E3,',',G17.9E3,')'), so each part is
        // right-justified in 17 columns: ` (  1.00000000     , 0.250000000     )`,
        // ` ( 0.100000000E+017,-0.150000000E+017)`; NaN and infinities too.
        format!(
            " ({},{})",
            fortran_g(self.re, 17, 9, Some(3)),
            fortran_g(self.im, 17, 9, Some(3))
        )
    }
}

impl RosyDisplay for &VE {
    fn rosy_display(self) -> String {
        // COSY (VEPRI): `(A,250(5(G14.7E3,A):/2X))`, two blanks, then five
        // elements per line, each followed by a blank; the last line has
        // one blank more (Intel COSY 10.2, probe fx_fmt2_ve).
        let mut text = self
            .chunks(5)
            .map(|line| {
                line.iter().fold(String::from("  "), |mut acc, x| {
                    acc.push_str(&display_ve_element(*x));
                    acc.push(' ');
                    acc
                })
            })
            .collect::<Vec<String>>()
            .join("\n");
        text.push(' ');
        text
    }
}

impl RosyDisplay for &DA {
    fn rosy_display(self) -> String {
        // Output in COSY format: multi-line with all coefficients

        // COSY's DAPRI leaves out the terms smaller than the current DAEPS
        // (|c| < eps; one equal to it is written). They stay stored, and
        // show again once DAEPS is lowered. The term numbers and the dash
        // line count only the terms written.
        let epsilon = get_runtime().map(|rt| rt.config.epsilon).unwrap_or(0.0);
        let mut sorted: Vec<_> = self
            .coeffs_iter()
            .into_iter()
            .filter(|(_, c)| !(c.abs() < epsilon))
            .collect();
        if sorted.is_empty() {
            return ALL_COMPONENTS_ZERO.to_string();
        }

        let sort_vars = get_config()
            .map(|config| config.num_vars)
            .unwrap_or(MAX_VARS);
        sorted.sort_by_cached_key(|(m, _)| {
            (
                m.total_order,
                cosy_display_rank(&m.exponents, sort_vars),
                m.exponents,
            )
        });

        // COSY (DAPRI): '(I6,2X,G22.16,I4,2X,8(2I2,1X))' per term, so the
        // term number is right-justified in 6 columns ("     9", "    10").
        let num_vars = get_runtime().map(|rt| rt.config.num_vars).ok();
        let mut output = String::new();
        output.push_str("     I  COEFFICIENT            ORDER EXPONENTS\n");
        for (idx, (monomial, coeff)) in sorted.iter().enumerate() {
            let exps = &monomial.exponents;
            let exp_str = build_exp_str(exps, num_vars.unwrap_or(exps.len()));
            output.push_str(&format!(
                "{:>6}  {}{:>4}  {}\n",
                idx + 1,
                display_da_coeff(*coeff),
                monomial.total_order,
                exp_str.trim_end()
            ));
        }
        output.push_str(&da_dash_line(sorted.len(), num_vars.unwrap_or(MAX_VARS)));
        output
    }
}

/// A DA or CD coefficient as COSY writes it: Fortran `G22.16`.
pub(crate) fn display_da_coeff(c: f64) -> String {
    fortran_g(c, 22, 16, None)
}

/// The dash line COSY's DAPRI writes under the last of `terms` terms:
/// `5 - INT(LOG10(terms))` blanks, then dashes up to column
/// `35 + INT(2.5 * min(variables, 16) + 0.5)`. So it starts under the last
/// term's number and has the same length whatever the coefficients are.
pub(crate) fn da_dash_line(terms: usize, num_vars: usize) -> String {
    // COSY takes the logarithm in single precision: LOG(FLOAT(IOUT)).
    let digits = ((terms.max(1) as f32).ln() as f64 / 10f64.ln()) as usize;
    let blanks = 5usize.saturating_sub(digits);
    let width = 35 + (num_vars.min(16) as f32 * 2.5 + 0.5) as usize;
    format!(
        "{}{}",
        " ".repeat(blanks),
        "-".repeat(width.saturating_sub(blanks))
    )
}

impl RosyDisplay for &CD {
    fn rosy_display(self) -> String {
        // Output in COSY format: multi-line with all complex coefficients

        // Unlike a DA, COSY's CDPRI writes every stored term, however small
        // against DAEPS (Intel COSY 10.2, probe fx_fmt2_eps): the parts are
        // written as stored.
        let mut sorted: Vec<_> = self
            .coeffs_iter()
            .into_iter()
            .filter(|(_, c)| c.re != 0.0 || c.im != 0.0)
            .collect();
        if sorted.is_empty() {
            return CD_ALL_COMPONENTS_ZERO.to_string();
        }

        let sort_vars = get_config()
            .map(|config| config.num_vars)
            .unwrap_or(MAX_VARS);
        sorted.sort_by_cached_key(|(m, _)| {
            (
                m.total_order,
                cosy_display_rank(&m.exponents, sort_vars),
                m.exponents,
            )
        });

        let mut output = String::new();
        output.push_str("     I  COEFFICIENTS                           ORDER EXPONENTS\n");
        for (idx, (monomial, coeff)) in sorted.iter().enumerate() {
            let real_coeff = coeff.re;
            let imag_coeff = coeff.im;
            let order = monomial.total_order;
            let exp_str = {
                let exps = &monomial.exponents;
                let nv = get_runtime()
                    .map(|rt| rt.config.num_vars)
                    .unwrap_or(exps.len());
                build_exp_str(exps, nv)
            };
            // COSY (CDPRI): '(I6,2(1X,G22.16),I4,2X,5(2I2,1X))'.
            output.push_str(&format!(
                "{:>6} {} {}{:>4}  {}\n",
                idx + 1,
                display_da_coeff(real_coeff),
                display_da_coeff(imag_coeff),
                order,
                exp_str.trim_end()
            ));
        }
        output.push_str(CD_END_LINE);
        output
    }
}

// Required as loops cast to `usize`
impl RosyDisplay for &usize {
    fn rosy_display(self) -> String {
        self.to_string()
    }
}

impl RosyDisplay for &str {
    fn rosy_display(self) -> String {
        self.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::RosyDisplay;

    #[test]
    fn vector_display_keeps_small_value_exponents() {
        let values = vec![0.546920369e-2, 0.937875496e-10];
        let displayed = values.rosy_display();

        assert!(displayed.contains(" 0.5469204E-002"), "got: {displayed:?}");
        assert!(displayed.contains(" 0.9378755E-010"), "got: {displayed:?}");
    }

    #[test]
    #[serial_test::serial]
    fn zero_da_display_matches_cosy() {
        crate::taylor::cleanup_taylor();
        crate::taylor::init_taylor(2, 2).unwrap();
        let value = crate::DA::zero();

        assert_eq!(
            value.rosy_display(),
            "     ALL COMPONENTS ZERO \n     ------------------- "
        );
        crate::taylor::cleanup_taylor();
    }
}
