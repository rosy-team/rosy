//! DAPRV and DAREV - DA vector print and read routines.
//!
//! DAPRV writes an array of DA vectors in COSY-format tabular output.
//! DAREV reads an array of DA vectors back from that format.

use anyhow::{Context, Result, bail};

use crate::taylor::Monomial;
use crate::taylor::{DA, get_config, get_runtime};

/// Write an array of DA vectors in COSY INFINITY DAPRV format.
///
/// Arguments:
/// - `array`: the DA vector array (`Vec<DA>`)
/// - `num_components`: number of components to print
/// - `max_vars`: maximum number of variables in the expansion
/// - `current_vars`: current number of main variables
/// - `unit`: output unit number (6 = stdout, otherwise file unit)
pub fn rosy_daprv(
    array: &impl crate::AsDaRef,
    num_components: impl crate::IntoF64,
    max_vars: impl crate::IntoF64,
    current_vars: impl crate::IntoF64,
    unit: impl crate::AsF64,
) -> Result<()> {
    let array = array.as_da_vec();
    let num_components = num_components.into_f64().round().max(0.0) as usize;
    let mp = max_vars.into_f64().round() as i64;
    let np = current_vars.into_f64().round() as i64;
    let unit = crate::rosy_as_u64(&unit);
    let output = format_daprv(&array, num_components, mp, np)?;

    if unit == 6 {
        crate::output::write_stdout(&output);
    } else {
        // Write to file
        // Write without the trailing newline that write_to_unit adds
        for line in output.lines() {
            crate::core::file_io::rosy_write_to_unit(unit, line)?;
        }
    }

    Ok(())
}

/// What DAPRV writes at each position of its exponent field, COSY's
/// layout (mpi_dafox.f SUBROUTINE DAPRV): positions 1..NP hold the
/// exponents of x1..x_NP, positions NP+1..MP a '0', and the positions
/// after MP the exponents of x_{NP+1}..x_NVMAX; the field is
/// NVMAX - NP + MP wide (MP is DAPRV's third argument, NP its fourth).
/// Entries are 0-based variable indices, None for a '0' slot.
fn daprv_layout(mp: i64, np: i64, nvmax: i64) -> Vec<Option<usize>> {
    let width = (nvmax - np + mp).max(0) as usize;
    let len = width.max(np.max(0) as usize).max(mp.max(0) as usize);
    let mut cout: Vec<Option<usize>> = vec![None; len];
    for p in 1..=np.max(0) {
        cout[p as usize - 1] = Some(p as usize - 1);
    }
    for p in (np + 1).max(1)..=mp {
        cout[p as usize - 1] = None;
    }
    for p in (mp + 1).max(1)..=width as i64 {
        cout[p as usize - 1] = Some((p - mp + np) as usize - 1);
    }
    cout.truncate(width);
    cout
}

/// Fortran `Gw.d` output of a REAL*8 as Intel Fortran writes it (checked
/// against Intel COSY 10.2's DAPRV, probe fx_normal_daprv1.fox): the value
/// rounded to d significant digits is 0.ddd x 10^e (e = 0 also when it
/// rounds to 0.1 at d decimals); for 0 <= e <= d it is
/// written F(w-4).(d-e) followed by four blanks, otherwise Ew.d
/// (0.ddd...E+xx, or 0.ddd...+xxx when |e| > 99). Zero is F(w-4).(d-1).
/// A value that does not fit is w asterisks.
pub(crate) fn format_fortran_g(value: f64, w: usize, d: usize) -> String {
    if !value.is_finite() {
        return format!("{value:>w$}");
    }
    let e = if value == 0.0 {
        1
    } else {
        // d significant digits, rounded: m.mmm e(k) -> 0.mmmm x 10^(k+1)
        let sci = format!("{:.*e}", d - 1, value.abs());
        let k: i64 = sci
            .split_once('e')
            .map_or(0, |(_, k)| k.parse().unwrap_or(0));
        k + 1
    };
    // Intel Fortran takes the F form for a value below 0.1 that rounds to
    // 0.1 at d decimals (COSY: -0.09999999999999 in G20.13 is
    // -0.1000000000000, though its 13-digit mantissa does not round up).
    let e = if value != 0.0 && e <= 0 {
        let f: f64 = format!("{:.*}", d, value.abs()).parse().unwrap_or(0.0);
        if f >= 0.1 { 0 } else { e }
    } else {
        e
    };
    let out = if (0..=d as i64).contains(&e) {
        let decimals = if value == 0.0 { d - 1 } else { d - e as usize };
        let mut f = format!("{:.*}", decimals, value.abs());
        if decimals == 0 {
            f.push('.');
        }
        let f = if value < 0.0 { format!("-{f}") } else { f };
        format!("{f:>width$}    ", width = w - 4)
    } else {
        let sci = format!("{:.*e}", d - 1, value.abs());
        let (mant, _) = sci.split_once('e').unwrap_or((&sci, "0"));
        let digits: String = mant.chars().filter(|c| c.is_ascii_digit()).collect();
        let exp = if e.abs() > 99 {
            format!("{}{:03}", if e < 0 { '-' } else { '+' }, e.abs())
        } else {
            format!("E{}{:02}", if e < 0 { '-' } else { '+' }, e.abs())
        };
        let sign = if value < 0.0 { "-" } else { "" };
        format!("{:>w$}", format!("{sign}0.{digits}{exp}"))
    };
    if out.len() > w { "*".repeat(w) } else { out }
}

/// Fortran `G14.7`, the field of a five-component DAPRV (and of DAREV).
fn format_cosy_g14_7(value: f64) -> String {
    format_fortran_g(value, 14, 7)
}

/// DAPRV's coefficient field for `na` components: G20.13 for one to three,
/// G16.9 for four, G14.7 for five (COSY 10.2); any other count stops COSY.
fn daprv_field(na: usize) -> Result<(usize, usize)> {
    match na {
        1..=3 => Ok((20, 13)),
        4 => Ok((16, 9)),
        5 => Ok((14, 7)),
        _ => bail!(
            "$$$ ERROR IN DAPRV, ILLEGAL NUMBER OF VECTORS (2ND ARGUMENT): {na}\n    BOUND = 5"
        ),
    }
}

/// Format DAPRV output the way COSY 10.2 does: one row per monomial (no
/// header), a leading blank, one Fortran G field per component (see
/// `daprv_field`), a blank, the exponents in hexadecimal in COSY's layout
/// (`daprv_layout`), and a line of 78 dashes. rosy-team/rosy#123 finding
/// 37: Rosy always wrote G14.7 and a field of max(6, ...) exponents,
/// ignoring the third argument.
fn format_daprv(array: &Vec<DA>, num_components: usize, mp: i64, np: i64) -> Result<String> {
    let rt = get_runtime().context("DAPRV requires DA to be initialized (call OV first)")?;
    let num_vars = rt.config.num_vars;
    let (w, d) = daprv_field(num_components)?;
    let layout = daprv_layout(mp, np, num_vars as i64);

    let mut output = String::new();

    // Collect all unique monomials across all components
    let mut all_monomials: Vec<Monomial> = Vec::new();
    for i in 0..num_components.min(array.len()) {
        for (m, _) in array[i].coeffs_iter() {
            if !all_monomials.contains(&m) {
                all_monomials.push(m);
            }
        }
    }

    // COSY's DAPRV writes the rows of each order by its monomial
    // number (taylor::cosy_numbering, the numbering DACODE reports); it
    // does not depend on NP (probe fx_normal_daprv1.fox).
    let numbering = crate::taylor::cosy_numbering::cosy_numbering(&rt)?;
    all_monomials.sort_by_cached_key(|m| {
        let idx = rt.monomial_index.get(m).copied().unwrap_or(u32::MAX);
        let number = numbering
            .cosy_number
            .get(idx as usize)
            .copied()
            .unwrap_or(u32::MAX);
        (m.total_order, number, m.exponents)
    });

    // Unlike WRITE, COSY's DAPRV writes every stored term, however small
    // against DAEPS (Intel COSY 10.2, probes fx_fmt2_eps and fx_fmt2_eps2:
    // 1e-25 at DAEPS 1e-20, 1e-12 at DAEPS 1e-10).
    let components = num_components.min(array.len());
    for monomial in &all_monomials {
        if (0..components).all(|comp_idx| array[comp_idx].get_coeff(monomial) == 0.0) {
            continue;
        }

        output.push(' ');
        for component in array.iter().take(components) {
            output.push_str(&format_fortran_g(component.get_coeff(monomial), w, d));
        }
        output.push(' ');
        for slot in &layout {
            let exponent = match slot {
                Some(v) if *v < num_vars => monomial.exponents.get(*v).copied().unwrap_or(0),
                _ => 0,
            };
            if exponent > 15 {
                bail!("$$$ ERROR IN DAPRV, EXPONENTS TOO LARGE");
            }
            output.push(
                char::from_digit(exponent as u32, 16)
                    .unwrap()
                    .to_ascii_uppercase(),
            );
        }
        output.push('\n');
    }
    output.push_str(&format!(" {}\n", "-".repeat(78)));

    Ok(output)
}

fn is_daprv_separator(line: &str) -> bool {
    let trimmed = line.trim();
    !trimmed.is_empty() && trimmed.chars().all(|c| c == '-')
}

/// Exponents of a DAPRV row's exponent field, read with `daprv_layout`
/// (hexadecimal digits, as DAPRV writes them).
fn daprv_exponents(token: &str, layout: &[Option<usize>]) -> Monomial {
    let mut exponents = [0u8; crate::taylor::MAX_VARS];
    for (ch, slot) in token.chars().zip(layout) {
        let e = ch.to_digit(16).unwrap_or_else(|| {
            crate::strict::lossy(|| format!("exponent digit {ch:?} in {token:?} read as 0"));
            0
        }) as u8;
        if let Some(v) = slot {
            if *v < crate::taylor::MAX_VARS {
                exponents[*v] = e;
            }
        }
    }
    Monomial::new(exponents)
}

fn parse_daprv_coefficient(field: &str) -> Result<f64> {
    let mut t = field.trim().replace(['D', 'd'], "E");
    // Fortran drops the E of a three-digit exponent: -0.1000000+101.
    if !t.contains(['E', 'e']) {
        if let Some(i) = t
            .char_indices()
            .skip(1)
            .find(|&(_, c)| c == '+' || c == '-')
            .map(|(i, _)| i)
        {
            t.insert(i, 'E');
        }
    }
    t.parse()
        .with_context(|| format!("Invalid DAPRV coefficient field '{field}'"))
}

fn exponent_token_is_digits(token: &str, nv: usize) -> bool {
    !token.is_empty() && token.len() <= nv.max(1) && token.chars().all(|c| c.is_ascii_hexdigit())
}

/// Width of one coefficient field of a DAPRV row with `components`
/// components (G20.13, G16.9 or G14.7; 14 otherwise).
fn daprv_field_width(components: usize) -> usize {
    daprv_field(components).map_or(14, |(w, _)| w)
}

/// COSY row: optional leading pad, `components` G fields, then the
/// exponent field of the layout's width.
fn is_cosy_daprv_row(line: &str, components: usize, nv: usize) -> bool {
    let line = line.trim_end();
    let body = line.strip_prefix(' ').unwrap_or(line);
    let fw = daprv_field_width(components);
    let coeff_end = fw * components;
    if body.len() < coeff_end {
        return false;
    }
    for i in 0..components {
        let field = &body[i * fw..(i + 1) * fw];
        if field.chars().all(|c| c == '*') {
            continue;
        }
        if parse_daprv_coefficient(field).is_err() {
            return false;
        }
    }
    let rest = body[coeff_end..].trim();
    rest.len() == nv && rest.chars().all(|c| c.is_ascii_hexdigit())
}

/// Legacy Rosy row: whitespace-separated coefficient and exponent token.
fn is_legacy_daprv_row(line: &str, nv: usize) -> bool {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    tokens.len() >= 2
        && parse_daprv_coefficient(tokens[0]).is_ok()
        && exponent_token_is_digits(tokens[1], nv)
}

fn parse_cosy_daprv_row(
    line: &str,
    components: usize,
    layout: &[Option<usize>],
) -> Result<(Monomial, Vec<f64>)> {
    let nv = layout.len();
    let line = line.trim_end();
    let body = line.strip_prefix(' ').unwrap_or(line);
    let fw = daprv_field_width(components);
    let coeff_end = fw * components;
    if body.len() < coeff_end {
        bail!("DAPRV row is too short for {components} components: '{line}'");
    }
    let exponent_token = body[coeff_end..]
        .split_whitespace()
        .next()
        .context("DAPRV row is missing its exponent field")?;
    if !exponent_token_is_digits(exponent_token, nv) && exponent_token.len() != nv {
        bail!("DAPRV row has a malformed exponent field '{exponent_token}'");
    }
    let monomial = daprv_exponents(exponent_token, layout);
    let mut coeffs = Vec::with_capacity(components);
    for i in 0..components {
        coeffs.push(parse_daprv_coefficient(&body[i * fw..(i + 1) * fw])?);
    }
    Ok((monomial, coeffs))
}

fn parse_legacy_daprv_row(line: &str, layout: &[Option<usize>]) -> Result<(Monomial, f64)> {
    let nv = layout.len();
    let tokens: Vec<&str> = line.split_whitespace().collect();
    if tokens.len() < 2 {
        bail!("Legacy DAPRV row needs a coefficient and an exponent: '{line}'");
    }
    if !exponent_token_is_digits(tokens[1], nv) {
        bail!(
            "Legacy DAPRV row has a malformed exponent field '{}'",
            tokens[1]
        );
    }
    let coeff = parse_daprv_coefficient(tokens[0])?;
    Ok((daprv_exponents(tokens[1], layout), coeff))
}

/// Read an array of DA vectors from COSY DAPRV format.
///
/// Arguments:
/// - `array`: the DA vector array to read into
/// - `num_components`: number of components to read
/// - `max_vars`: maximum number of variables
/// - `current_vars`: current number of main variables  
/// - `unit`: input unit number
pub fn rosy_darev(
    array: &mut impl crate::AsDaDst,
    num_components: impl crate::IntoF64,
    _max_vars: impl crate::IntoF64,
    current_vars: impl crate::IntoF64,
    unit: impl crate::AsF64,
) -> Result<()> {
    let num_components = crate::rosy_as_usize(&num_components.into_f64());
    let _max_vars = _max_vars.into_f64().round() as i64;
    let _current_vars = current_vars.into_f64().round() as i64;
    let unit = crate::rosy_as_u64(&unit);
    let dest = array;
    let mut array = dest.load_da_vec();
    // Ensure array is big enough and zeroed
    while array.len() < num_components {
        array.push(DA::zero());
    }
    for i in 0..num_components.min(array.len()) {
        array[i] = DA::zero();
    }

    let num_vars = get_runtime().map(|rt| rt.config.num_vars).unwrap_or(0);
    // COSY's DAREV reads the exponent field in DAPRV's layout, with its
    // third and fourth arguments in the same roles.
    let layout = daprv_layout(_max_vars, _current_vars, num_vars as i64);
    let nv = layout.len();

    let components = num_components.min(array.len());
    let first_data_line = loop {
        let line = crate::core::file_io::rosy_read_from_unit(unit)
            .context("Failed to read line in DAREV")?;
        if is_daprv_separator(&line) {
            dest.store_da_vec(array);
            return Ok(());
        }
        if !line.trim().is_empty() {
            break line;
        }
    };

    let use_cosy = is_cosy_daprv_row(&first_data_line, components, nv);
    let use_legacy = is_legacy_daprv_row(&first_data_line, nv);
    if !use_cosy && !use_legacy {
        bail!(
            "DAREV could not recognize DAPRV layout in '{}'",
            first_data_line.trim_end()
        );
    }

    if use_legacy && !use_cosy {
        let mut comp_idx = 0;
        let mut line = first_data_line;
        loop {
            if is_daprv_separator(&line) {
                comp_idx += 1;
                if comp_idx >= components {
                    break;
                }
            } else if !line.trim().is_empty() {
                let (monomial, coeff) = parse_legacy_daprv_row(&line, &layout)?;
                if coeff != 0.0 {
                    array[comp_idx].set_coeff(monomial, coeff);
                }
            }
            line = crate::core::file_io::rosy_read_from_unit(unit)
                .context("Failed to read legacy Rosy DAPRV data in DAREV")?;
        }
    } else {
        let mut line = first_data_line;
        loop {
            if is_daprv_separator(&line) {
                break;
            }
            if !line.trim().is_empty() {
                let (monomial, coeffs) = parse_cosy_daprv_row(&line, components, &layout)?;
                for (comp_idx, coeff) in coeffs.into_iter().enumerate() {
                    if coeff != 0.0 {
                        array[comp_idx].set_coeff(monomial, coeff);
                    }
                }
            }
            line = crate::core::file_io::rosy_read_from_unit(unit)
                .context("Failed to read COSY DAPRV data in DAREV")?;
        }
    }
    dest.store_da_vec(array);

    Ok(())
}

/// DATRN: Transform independent variables x_i with a_i*x_i + c_i for i = m1..=m2
///
/// Arguments:
/// - `input`: the input DA vector array (`Vec<DA>`)
/// - `scales`: array of scale factors a_i, indexed by variable number (a_i = `scales[i-1]`)
/// - `shifts`: array of translation factors c_i
/// - `m1`: start index (1-based)
/// - `m2`: end index (1-based, inclusive)
/// - `output`: DA vector array to write results into
pub fn rosy_datrn(
    input: &Vec<DA>,
    scales: &Vec<f64>,
    shifts: &Vec<f64>,
    m1: usize,
    m2: usize,
    output: &mut Vec<DA>,
) -> Result<()> {
    use crate::taylor::MAX_VARS;

    let config = get_config().context("DATRN requires DA to be initialized (call OV first)")?;
    let num_vars = config.num_vars;

    // Build substitution DAs: for each variable i (1-based), build the DA for the new expression.
    // Variables outside [m1, m2] are identity: new_x_i = x_i.
    // Variables inside [m1, m2] become: new_x_i = a_i * x_i + c_i.
    // COSY 10.2 transforms the same variables for m1..m2 = 3..2 as for 2..3.
    let (lo, hi) = (m1.min(m2), m1.max(m2));
    let mut substitutions: Vec<DA> = Vec::with_capacity(num_vars);
    for var_idx in 1..=num_vars {
        if var_idx >= lo && var_idx <= hi {
            // a_i and c_i are indexed by the variable number i (COSY manual
            // A.4: "transforms x_i with a_i x_i + c_i for i = m1..m2"), not
            // by the position from m1.
            let arr_idx = var_idx - 1;
            let a_i = if arr_idx < scales.len() {
                scales[arr_idx]
            } else {
                1.0
            };
            let c_i = if arr_idx < shifts.len() {
                shifts[arr_idx]
            } else {
                0.0
            };

            // Build: a_i * x_i + c_i
            let x_i = DA::variable(var_idx)
                .with_context(|| format!("DATRN: failed to create DA variable {}", var_idx))?;
            let scaled = (&x_i * a_i)
                .with_context(|| format!("DATRN: failed to scale DA variable {}", var_idx))?;
            let shifted = (scaled + DA::from_coeff(c_i))
                .with_context(|| format!("DATRN: failed to shift DA variable {}", var_idx))?;
            substitutions.push(shifted);
        } else {
            // Identity substitution: new_x_i = x_i
            let x_i = DA::variable(var_idx).with_context(|| {
                format!("DATRN: failed to create identity DA variable {}", var_idx)
            })?;
            substitutions.push(x_i);
        }
    }

    // Resize output to match input
    output.resize_with(input.len(), DA::zero);

    // For each DA in input, perform polynomial composition
    for (comp_idx, da_in) in input.iter().enumerate() {
        let mut result = DA::zero();

        // Iterate over each term c * x_1^e1 * x_2^e2 * ... in the input DA
        for (monomial, coeff) in da_in.coeffs_iter() {
            if coeff.abs() <= config.epsilon {
                continue;
            }

            // Evaluate monomial at substituted variables:
            // Monomial contribution = coeff * prod_i (substitutions[i])^exponents[i]
            let mut term = DA::from_coeff(coeff);
            for var_0idx in 0..num_vars.min(MAX_VARS) {
                let exp = monomial.exponents[var_0idx] as usize;
                if exp == 0 {
                    continue;
                }
                // Raise substitution[var_0idx] to the power `exp`
                let mut power = DA::from_coeff(1.0);
                for _ in 0..exp {
                    power = (&power * &substitutions[var_0idx]).with_context(|| {
                        format!(
                            "DATRN: failed to multiply DA powers for var {}",
                            var_0idx + 1
                        )
                    })?;
                }
                term = (&term * &power).with_context(|| {
                    format!(
                        "DATRN: failed to multiply term by power for var {}",
                        var_0idx + 1
                    )
                })?;
            }

            // Accumulate into result
            result = (result + term)
                .with_context(|| "DATRN: failed to accumulate result DA".to_string())?;
        }

        output[comp_idx] = result;
    }

    Ok(())
}

/// DAPLU: Replace independent variable xi by constant C in a DA vector.
///
/// For each term c·x₁^e₁·…·xᵢ^eᵢ·…·xₙ^eₙ, the result accumulates
/// c·C^eᵢ into the monomial with the i-th exponent set to zero.
///
/// Arguments:
/// - `da_in`:   source DA array
/// - `var_idx`: 1-based index of the variable to substitute
/// - `c`:       constant value to substitute for xᵢ
/// - `result`:  output DA array
pub fn rosy_daplu(
    da_in: &impl crate::AsDaRef,
    var_idx: impl crate::IntoF64,
    c: impl crate::AsF64,
    result: &mut impl crate::AsDaDst,
) -> Result<()> {
    use rustc_hash::FxHashMap;
    let da_in = da_in.as_da_vec();
    let var_idx = crate::rosy_as_usize(&var_idx.into_f64());
    let c = c.as_f64_val();
    let mut out = result.load_da_vec();

    let config = get_config().context("DAPLU requires DA to be initialized (call OV first)")?;
    let var_0idx = var_idx
        .checked_sub(1)
        .ok_or_else(|| anyhow::anyhow!("DAPLU: var_idx must be >= 1, got {}", var_idx))?;
    if var_0idx >= config.num_vars {
        bail!(
            "DAPLU: var_idx {} out of range [1, {}]",
            var_idx,
            config.num_vars
        );
    }

    out.resize_with(da_in.len(), DA::zero);

    for (comp_idx, da) in da_in.iter().enumerate() {
        let mut accum: FxHashMap<Monomial, f64> = FxHashMap::default();

        for (monomial, coeff) in da.coeffs_iter() {
            if monomial.total_order as u32 > config.max_order {
                continue;
            }
            if coeff.abs() <= config.epsilon {
                continue;
            }
            let e_v = monomial.exponents[var_0idx] as i32;
            let contribution = coeff * c.powi(e_v);
            if contribution.abs() <= config.epsilon {
                continue;
            }
            let mut new_exps = monomial.exponents;
            new_exps[var_0idx] = 0;
            let new_mono = Monomial::new(new_exps);
            *accum.entry(new_mono).or_insert(0.0) += contribution;
        }

        out[comp_idx] = DA::from_coeffs(accum);
    }
    result.store_da_vec(out);

    Ok(())
}

/// Shared body of DADIU and DADMU: divide each DA by x_i and, for DADMU,
/// multiply by x_j.
///
/// COSY divides only when every term of the DA contains x_i (manual A.4:
/// "If the division is not possible, 0 is returned"). One term without
/// x_i, a constant included, makes the whole result 0, and COSY's 0 is a
/// real number (`None` here); a DA that is already zero stays a zero DA.
fn divide_by_variable(
    name: &str,
    da_in: &[DA],
    var_i: usize,
    var_j: Option<usize>,
) -> Result<Vec<Option<DA>>> {
    let config = get_config()
        .with_context(|| format!("{name} requires DA to be initialized (call DAINI first)"))?;
    let check = |v: usize, what: &str| -> Result<usize> {
        match v.checked_sub(1) {
            Some(v0) if v0 < config.num_vars => Ok(v0),
            _ => bail!("{name}: {what} {} out of range [1, {}]", v, config.num_vars),
        }
    };
    // DANOTW stores one power of x_v as exponent w_v.
    let unit_of = |v0: usize| -> Result<u8> {
        let rt = crate::taylor::get_runtime()?;
        Ok(rt.monomial_list[rt.variable_indices[v0] as usize].exponents[v0])
    };
    let (i0, ui, j) = match var_j {
        // COSY 10.2: DADIU by a variable number above the DAINI count is
        // not an error; no term contains it, so the result is 0.
        None if var_i > config.num_vars => {
            return Ok(da_in
                .iter()
                .map(|da| if da.is_zero() { Some(DA::zero()) } else { None })
                .collect());
        }
        None => {
            let i0 = check(var_i, "variable index")?;
            (i0, unit_of(i0)?, None)
        }
        Some(var_j) => {
            // COSY 10.2 stops when the two variables carry different DANOTW
            // weights, and treats a variable past the DAINI count (either
            // one: DADMU 1 3 and DADMU 3 1 with two variables) as one.
            let weights_differ = || {
                anyhow::anyhow!(
                    "$$$ ERROR IN {name}, THE DA WEIGHTS OF DIVIDING AND MULTIPLYING VARIABLES HAVE TO AGREE"
                )
            };
            let i0 = check(var_i, "variable index").map_err(|_| weights_differ())?;
            let j0 = check(var_j, "second variable index").map_err(|_| weights_differ())?;
            let (ui, uj) = (unit_of(i0)?, unit_of(j0)?);
            if ui != uj {
                return Err(weights_differ());
            }
            (i0, ui, Some(j0))
        }
    };

    let mut out = Vec::with_capacity(da_in.len());
    for da in da_in {
        let terms = da.coeffs_iter();
        if terms.iter().any(|(m, _)| m.exponents[i0] < ui) {
            out.push(None);
            continue;
        }
        let mut accum: rustc_hash::FxHashMap<Monomial, f64> = Default::default();
        for (monomial, coeff) in terms {
            let mut e = monomial.exponents;
            e[i0] -= ui;
            if let Some(j0) = j {
                e[j0] = e[j0].saturating_add(ui);
            }
            *accum.entry(Monomial::new(e)).or_insert(0.0) += coeff;
        }
        out.push(Some(DA::from_coeffs(accum)));
    }
    Ok(out)
}

/// DADIU: Divide a DA by independent variable x_i (COSY `DADIU i in out`).
///
/// Returns 0 when some term of the DA does not contain x_i; see
/// [`divide_by_variable`].
pub fn rosy_dadiu(
    var_idx: impl crate::IntoF64,
    da_in: &impl crate::AsDaRef,
    result: &mut impl crate::AsDaDst,
) -> Result<()> {
    let var_idx = crate::rosy_as_usize(&var_idx.into_f64());
    let out = divide_by_variable("DADIU", &da_in.as_da_vec(), var_idx, None)?;
    result.store_da_results(out);
    Ok(())
}

/// DADMU: Divide a DA by x_i, then multiply by x_j (COSY `DADMU i j in out`).
///
/// Returns 0 when some term of the DA does not contain x_i; see
/// [`divide_by_variable`].
pub fn rosy_dadmu(
    var_i: impl crate::IntoF64,
    var_j: impl crate::IntoF64,
    da_in: &impl crate::AsDaRef,
    result: &mut impl crate::AsDaDst,
) -> Result<()> {
    let var_i = crate::rosy_as_usize(&var_i.into_f64());
    let var_j = crate::rosy_as_usize(&var_j.into_f64());
    let out = divide_by_variable("DADMU", &da_in.as_da_vec(), var_i, Some(var_j))?;
    result.store_da_results(out);
    Ok(())
}

/// DACLIW: Extract the linear (first-order) coefficients of a DA.
///
/// The result array `linear[i]` receives the coefficient of xᵢ₊₁ (1-based)
/// in the first DA component. When order-weighted DA is in use, the weighted
/// linear coefficients are extracted.
///
/// Arguments:
/// - `da`:     source DA array (first component used)
/// - `n`:      number of linear coefficients to extract
/// - `linear`: output vector of size n
pub fn rosy_dacliw(
    da: &impl crate::AsDaRef,
    n: impl crate::IntoF64,
    linear: &mut impl crate::PolvalReDst,
) -> Result<()> {
    let config = get_config().context("DACLIW requires DA to be initialized (call OV first)")?;
    let da = da.as_da_vec();
    let n = crate::rosy_as_usize(&n.into_f64());
    let zero;
    let da_ref = match da.first() {
        Some(d) => d,
        None => {
            zero = DA::zero();
            &zero
        }
    };

    let mut out = linear.load_re_vec();
    out.resize(n, 0.0);

    for i in 0..n {
        if i < config.num_vars {
            let mono = Monomial::variable(i);
            out[i] = da_ref.get_coeff(&mono);
        } else {
            out[i] = 0.0;
        }
    }
    linear.store_re_vec(out);

    Ok(())
}

/// DACQLC: Extract coefficients up to second order from a DA.
///
/// Decomposes the first DA component as:  xᵀHx/2 + Lx + c
///
/// - `hessian[i][j]` = ∂²f/(∂xᵢ∂xⱼ) = coeff(xᵢxⱼ) for i≠j, 2·coeff(xᵢ²) for i=j
/// - `linear[i]`     = coeff of xᵢ₊₁
/// - `*constant`     = constant term
///
/// Arguments:
/// - `da`:       source DA array (first component used)
/// - `n`:        size of the linear and Hessian arrays
/// - `hessian`:  n×n output matrix
/// - `linear`:   n-element output vector
/// - `constant`: output scalar (constant term)
pub fn rosy_dacqlc(
    da: &impl crate::AsDaRef,
    n: usize,
    hessian: &mut impl crate::ReMatDst,
    linear: &mut impl crate::PolvalReDst,
    constant: &mut impl crate::SetF64,
) -> Result<()> {
    let (mut h, mut l, mut c) = (hessian.load_re_mat(), linear.load_re_vec(), 0.0);
    dacqlc_vec(&da.as_da_vec(), n, &mut h, &mut l, &mut c)?;
    hessian.store_re_mat(h);
    linear.store_re_vec(l);
    constant.set_f64(c);
    Ok(())
}

fn dacqlc_vec(
    da: &Vec<DA>,
    n: usize,
    hessian: &mut Vec<Vec<f64>>,
    linear: &mut Vec<f64>,
    constant: &mut f64,
) -> Result<()> {
    use crate::taylor::MAX_VARS;

    let config = get_config().context("DACQLC requires DA to be initialized (call OV first)")?;

    let da_ref = da.first().context("DACQLC: DA vector is empty")?;

    // Constant term
    *constant = da_ref.get_coeff(&Monomial::constant());

    // Linear terms: the first n entries; the rest of a longer array is
    // left alone (COSY 10.2: L(3) keeps its value for size 2).
    if linear.len() < n {
        linear.resize(n, 0.0);
    }
    for i in 0..n {
        if i < config.num_vars {
            linear[i] = da_ref.get_coeff(&Monomial::variable(i));
        } else {
            linear[i] = 0.0;
        }
    }

    // Quadratic (Hessian) terms. COSY 10.2 writes the whole n x n block,
    // zeros where n is above the number of variables.
    if hessian.len() < n {
        hessian.resize_with(n, || vec![0.0; n]);
    }
    for row in hessian.iter_mut().take(n) {
        row.resize(n.max(row.len()), 0.0);
        row[..n].fill(0.0);
    }

    for i in 0..n.min(config.num_vars) {
        for j in 0..n.min(config.num_vars) {
            let coeff = if i == j {
                let mut exps = [0u8; MAX_VARS];
                exps[i] = 2;
                let mono = Monomial::new(exps);
                2.0 * da_ref.get_coeff(&mono)
            } else {
                let mut exps = [0u8; MAX_VARS];
                exps[i] = 1;
                exps[j] = 1;
                let mono = Monomial::new(exps);
                da_ref.get_coeff(&mono)
            };
            hessian[i][j] = coeff;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serial_test::serial;

    use crate::RosyValue;
    use crate::taylor::{cleanup_taylor, init_taylor};

    #[test]
    fn exponent_layout_follows_cosy() {
        // COSY 10.2 DAPRV (mp, np, nvmax): positions 1..np hold x1..x_np,
        // np+1..mp a '0', then x_{np+1}..x_nvmax; width nvmax - np + mp
        // (probe fx_normal_daprv1.fox: widths 3, 5, 2 and 8 for nvmax 3).
        let (z, v) = (None, Some);
        assert_eq!(daprv_layout(6, 2, 2), vec![v(0), v(1), z, z, z, z]);
        assert_eq!(
            daprv_layout(6, 4, 6),
            vec![v(0), v(1), v(2), v(3), z, z, v(4), v(5)]
        );
        assert_eq!(daprv_layout(6, 6, 6).len(), 6);
        assert_eq!(daprv_layout(3, 3, 3), vec![v(0), v(1), v(2)]);
        assert_eq!(daprv_layout(4, 2, 3), vec![v(0), v(1), z, z, v(2)]);
        assert_eq!(daprv_layout(2, 3, 3), vec![v(0), v(1)]);
        assert_eq!(daprv_layout(6, 1, 3), vec![v(0), z, z, z, z, z, v(1), v(2)]);
    }

    // Fields of Intel COSY 10.2's DAPRV (probe fx_normal_daprv1.fox).
    #[test]
    fn fortran_g_matches_cosy_daprv_fields() {
        let g20 = |x| format_fortran_g(x, 20, 13);
        assert_eq!(g20(1.0), "  1.000000000000    ");
        assert_eq!(g20(0.1), " 0.1000000000000    ");
        assert_eq!(g20(-0.09999999999999), "-0.1000000000000    ");
        assert_eq!(g20(123456.789012345678), "  123456.7890123    ");
        assert_eq!(g20(1e13), " 0.1000000000000E+14");
        assert_eq!(g20(9999999999999.4), "  9999999999999.    ");
        assert_eq!(g20(-1.5e-7), "-0.1500000000000E-06");
        assert_eq!(g20(0.0), "  0.000000000000    ");
        assert_eq!(g20(7.25e-20), " 0.7250000000000E-19");
        assert_eq!(g20(-0.999999999999999), " -1.000000000000    ");
        let g16 = |x| format_fortran_g(x, 16, 9);
        assert_eq!(g16(1e9), " 0.100000000E+10");
        assert_eq!(g16(999999999.4), "  999999999.    ");
        assert_eq!(g16(-0.12345678912345), "-0.123456789    ");
        assert_eq!(g16(0.0), "  0.00000000    ");
        assert_eq!(format_cosy_g14_7(-1e100), "-0.1000000+101");
        assert_eq!(parse_daprv_coefficient("-0.1000000+101").unwrap(), -1e100);
        assert_eq!(parse_daprv_coefficient(" 0.1000000E+08").unwrap(), 1e7);
        assert_eq!(format_cosy_g14_7(9999999.4), "  9999999.    ");
        assert_eq!(format_cosy_g14_7(-1e7), "-0.1000000E+08");
        assert_eq!(format_cosy_g14_7(123456.789012), "  123456.8    ");
    }

    #[test]
    fn g14_7_matches_cosy_fixed_and_scientific_fields() {
        assert_eq!(format_cosy_g14_7(0.9999439), " 0.9999439    ");
        assert_eq!(format_cosy_g14_7(-0.0001785528), "-0.1785528E-03");
        assert_eq!(format_cosy_g14_7(-0.01059182), "-0.1059182E-01");
        assert_eq!(format_cosy_g14_7(0.000001891319), " 0.1891319E-05");
        assert_eq!(format_cosy_g14_7(0.0), "  0.000000    ");
    }

    #[test]
    #[serial]
    fn format_daprv_puts_components_in_cosy_columns() {
        cleanup_taylor();
        init_taylor(2, 2).unwrap();

        let monomial = Monomial::variable(0);
        let mut map = vec![DA::zero(), DA::zero(), DA::zero(), DA::zero(), DA::zero()];
        for (component, coefficient) in
            map.iter_mut()
                .zip([0.9999439, -0.0001785528, -0.01059182, 0.000001891319, 0.0])
        {
            component.set_coeff(monomial.clone(), coefficient);
        }

        let out = format_daprv(&map, 5, 6, 2).unwrap();
        assert_eq!(
            out,
            concat!(
                "  0.9999439    -0.1785528E-03-0.1059182E-01 0.1891319E-05  0.000000     100000\n",
                " ------------------------------------------------------------------------------\n"
            )
        );

        cleanup_taylor();
    }

    #[test]
    #[serial]
    fn format_daprv_pads_exponent_slots_when_max_vars_exceeds_current() {
        cleanup_taylor();
        init_taylor(2, 2).unwrap();

        let da = DA::variable(1).unwrap();
        let out = format_daprv(&vec![da], 1, 6, 2).unwrap();
        let exp_col: Vec<&str> = out
            .lines()
            .filter(|l| !l.trim().chars().all(|c| c == '-'))
            .filter_map(|l| l.split_whitespace().nth(1))
            .collect();

        assert_eq!(exp_col, vec!["100000"]);
        cleanup_taylor();
    }

    #[test]
    #[serial]
    fn darev_reads_the_same_padded_exponent_width() {
        cleanup_taylor();
        init_taylor(2, 2).unwrap();

        let layout = daprv_layout(6, 2, 2);
        let m = daprv_exponents("100000", &layout);
        assert_eq!(layout.len(), 6);
        assert_eq!(m.exponents[0], 1);
        assert!(m.exponents[1..].iter().all(|&e| e == 0));
        // Hex digits, and the slots after NP land on the later variables.
        let m = daprv_exponents("B1002", &daprv_layout(4, 2, 3));
        assert_eq!(&m.exponents[..3], &[11, 1, 2]);

        cleanup_taylor();
    }

    #[test]
    fn layout_detection_prefers_cosy_columns_over_line_length() {
        let cosy = "  0.9999439    -0.1785528E-03-0.1059182E-01 0.1891319E-05 0.0000000E+00 100000";
        assert!(is_cosy_daprv_row(cosy, 5, 6));
        assert!(!is_legacy_daprv_row(cosy, 6));

        let legacy = "  0.9999439 100000";
        assert!(!is_cosy_daprv_row(legacy, 5, 6));
        assert!(is_legacy_daprv_row(legacy, 6));

        let garbage = "hello world";
        assert!(!is_cosy_daprv_row(garbage, 5, 6));
        assert!(!is_legacy_daprv_row(garbage, 6));
    }

    // COSY 10.2 (probe fx_da_errdadmu13.fox): DADMU 1 3 F G with two
    // variables stops with this message (x3 carries no weight).
    #[test]
    #[serial]
    fn dadmu_to_a_variable_past_daini_is_an_error() {
        cleanup_taylor();
        init_taylor(3, 2).unwrap();
        let f = vec![(&DA::variable(1).unwrap() * &DA::variable(2).unwrap()).unwrap()];
        let mut g: Vec<DA> = Vec::new();
        let err = rosy_dadmu(1.0, 3.0, &f, &mut g).unwrap_err().to_string();
        let ok = rosy_dadmu(1.0, 2.0, &f, &mut g);
        cleanup_taylor();
        assert_eq!(
            err,
            "$$$ ERROR IN DADMU, THE DA WEIGHTS OF DIVIDING AND MULTIPLYING VARIABLES HAVE TO AGREE"
        );
        assert!(ok.is_ok());
    }

    // COSY 10.2 (probe fx_da_errdadmu31fg.fox) gives the same message for
    // DADMU 3 1. At the largest number of variables Rosy supports, the
    // last variable works and one past it is the same error (not an
    // index past the runtime's tables).
    #[test]
    #[serial]
    fn dadmu_variable_numbers_at_and_past_the_last() {
        cleanup_taylor();
        init_taylor(1, crate::taylor::MAX_VARS).unwrap();
        let n = crate::taylor::MAX_VARS as f64;
        let f = vec![DA::variable(1).unwrap()];
        let mut g: Vec<DA> = Vec::new();
        let last = rosy_dadmu(1.0, n, &f, &mut g);
        let past_j = rosy_dadmu(1.0, n + 1.0, &f, &mut g).map_err(|e| e.to_string());
        let past_i = rosy_dadmu(n + 1.0, 1.0, &f, &mut g).map_err(|e| e.to_string());
        cleanup_taylor();
        assert!(last.is_ok());
        assert!(past_j.unwrap_err().contains("HAVE TO AGREE"));
        assert!(past_i.unwrap_err().contains("HAVE TO AGREE"));
        cleanup_taylor();
        init_taylor(3, 2).unwrap();
        let f = vec![(&DA::variable(1).unwrap() * &DA::variable(2).unwrap()).unwrap()];
        let three_one = rosy_dadmu(3.0, 1.0, &f, &mut g).map_err(|e| e.to_string());
        cleanup_taylor();
        assert!(three_one.unwrap_err().contains("HAVE TO AGREE"));
    }

    // DADIU by the last variable divides; by one past it gives 0 (COSY
    // 10.2: DADIU 2 F G of x1x2 is x1, DADIU 3 F G is 0).
    #[test]
    #[serial]
    fn dadiu_at_and_past_the_last_variable() {
        cleanup_taylor();
        init_taylor(3, 2).unwrap();
        let x1 = DA::variable(1).unwrap();
        let f = vec![(&x1 * &DA::variable(2).unwrap()).unwrap()];
        let mut g: Vec<RosyValue> = Vec::new();
        rosy_dadiu(2.0, &f, &mut g).unwrap();
        let at = matches!(&g[0], RosyValue::DA(d) if *d == x1);
        rosy_dadiu(3.0, &f, &mut g).unwrap();
        let past = matches!(g[0], RosyValue::RE(v) if v == 0.0);
        cleanup_taylor();
        assert!(at, "DADIU 2 of x1x2 is x1");
        assert!(past, "DADIU 3 with two variables is the real 0");
    }

    // COSY 10.2 stops the same way when x_i and x_j have different DANOTW
    // weights (its message names that case).
    #[test]
    #[serial]
    fn dadmu_between_different_weights_is_an_error() {
        cleanup_taylor();
        crate::taylor::set_weight_vector(vec![1, 2]).unwrap();
        init_taylor(4, 2).unwrap();
        let f = vec![(&DA::variable(1).unwrap() * &DA::variable(2).unwrap()).unwrap()];
        let mut g: Vec<DA> = Vec::new();
        let err = rosy_dadmu(1.0, 2.0, &f, &mut g).map_err(|e| e.to_string());
        let same = rosy_dadmu(1.0, 1.0, &f, &mut g);
        cleanup_taylor();
        assert!(err.unwrap_err().contains("HAVE TO AGREE"));
        assert!(same.is_ok());
    }

    // DADIU by variable 0 has no meaning; COSY's DAINT says "VARIABLE
    // NUMBER IS 0" for the same mistake. Rosy reports it instead of
    // reading exponent -1.
    #[test]
    #[serial]
    fn dadiu_by_variable_zero_is_an_error() {
        cleanup_taylor();
        init_taylor(3, 2).unwrap();
        let f = vec![DA::variable(1).unwrap()];
        let mut g: Vec<DA> = Vec::new();
        let r = rosy_dadiu(0.0, &f, &mut g);
        cleanup_taylor();
        assert!(r.unwrap_err().to_string().contains("out of range"));
    }
}
