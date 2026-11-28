//! # Differential Algebra (DA) Statements
//!
//! Statements for initializing and working with Taylor series (DA/CD) values.
//!
//! ## Initialization & Configuration
//!
//! - **[`da_init`]** — `OV order nvars;` — initialize the DA environment
//! - **[`daeps`]** — `DAEPS eps;` — set DA epsilon
//! - **[`danot`]** — `DANOT order;` — set DA notation order
//! - **[`datrn`]** — `DATRN var;` — DA truncation
//!
//! ## Printing & I/O
//!
//! - **[`daprv`]** — `DAPRV ...;` — print DA values
//! - **[`darev`]** — `DAREV ...;` — reverse-print DA values
//! - **[`darea`]** — `DAREA unit da_var num_vars;` — read a DA vector from file
//! - **[`dapew`]** — `DAPEW unit da_var var_i order_n;` — print order-n part in variable xᵢ
//!
//! ## Coefficient Access
//!
//! - **[`dapee`]** — `DAPEE da_var id result;` — get coefficient by TRANSPORT notation id
//! - **[`dapea`]** — `DAPEA da_var exps_array size result;` — get coefficient by exponent array
//! - **[`dapep`]** — `DAPEP da_var id m result;` — get parameter-dependent component
//! - **[`dacliw`]** — `DACLIW da n linear;` — extract linear (first-order) coefficients
//! - **[`dacqlc`]** — `DACQLC da n hessian linear constant;` — extract quadratic Lie coefficients
//!
//! ## In-Place Arithmetic
//!
//! DASCL, DASGN, DADER, DANORO and DANORS have two forms: COSY's in a
//! `.fox` file (listed second) and Rosy's own in a `.rosy` file.
//!
//! - **[`dascl`]** — `DASCL da_var scalar;` — scale all coefficients by a factor;
//!   `.fox`: `DASCL F i a G;` — replace x_i by a·x_i
//! - **[`dasgn`]** — `DASGN da_var;` — negate all coefficients;
//!   `.fox`: `DASGN F n S G;` — flip variables to make linear coefficients positive
//! - **[`dader`]** — `DADER da_var var_index;` — partial derivative w.r.t. variable;
//!   `.fox`: `DADER i F G;`
//! - **[`daint`]** — `DAINT da_var var_index;` — integration w.r.t. variable
//!
//! ## Filtering & Term Removal
//!
//! - **[`danoro`]** — `DANORO da_var;` — remove odd-order terms;
//!   `.fox`: `DANORO F i m C N;` — maximum norms of power-sorted parts
//! - **[`danors`]** — `DANORS da_var threshold;` — remove coefficients below threshold;
//!   `.fox`: `DANORS F i m C N;` — summation norms of power-sorted parts
//!
//! ## Substitution & Algebra
//!
//! - **[`daplu`]** — `DAPLU da_in i C result;` — plug (replace variable xᵢ with constant C)
//! - **[`dadiu`]** — `DADIU i da_in result;` — divide by independent variable xᵢ
//! - **[`dadmu`]** — `DADMU i j da_in result;` — divide by xᵢ then multiply by xⱼ
//!
//! ## Analysis
//!
//! - **[`daest`]** — `DAEST da_var i j result;` — estimate size of j-th order terms
//!
//! ## Evaluation
//!
//! - **[`mtree`]** — `MTREE ...;` — tree representation for fast DA evaluation

pub mod cdf2;
pub mod cdflo;
pub mod cdnf;
pub mod cdnfda;
pub mod cdnfds;
pub mod da_init;
pub mod dacliw;
pub mod dacode;
pub mod dacqlc;
pub mod dader;
pub mod dadiu;
pub mod dadmu;
pub mod daeps;
pub mod daepsm;
pub mod daest;
pub mod dafilt;
pub mod daflo;
pub mod dafset;
pub mod dagmd;
pub mod daint;
pub mod danoro;
pub mod danors;
pub mod danot;
pub mod danotw;
pub mod danow;
pub mod dapea;
pub mod dapee;
pub mod dapep;
pub mod dapew;
pub mod daplu;
pub mod daprv;
pub mod daran;
pub mod darea;
pub mod darev;
pub mod dascl;
pub mod dasgn;
pub mod datrn;
pub mod epsmin;
pub mod mtree;

use crate::program::expressions::Expr;
use crate::resolve::{ExprRecipe, ResolutionRule, ScopeContext, TypeResolver};
use crate::syntax_config;
use crate::transpile::TranspileableExpr;
use rosy_lib::RosyType;

/// Fox `VARIABLE X mem` is otherwise RE; DA/CD statement dests must be cells.
pub(crate) fn wire_da_result_cell(
    dest: &Expr,
    resolver: &mut TypeResolver,
    ctx: &mut ScopeContext,
    stmt: &str,
) {
    let Some(name) = dest.as_bare_variable_name() else {
        return;
    };
    let Some(slot) = ctx.variables.get(name).cloned() else {
        return;
    };
    if let Some(node) = resolver.nodes.get_mut(&slot) {
        if syntax_config::is_cosy_syntax() {
            node.rule = ResolutionRule::InferredFrom {
                recipe: ExprRecipe::Literal(RosyType::ANY()),
                reason: format!("{stmt} dest (COSY cell)"),
            };
            node.resolved = Some(RosyType::ANY());
            node.depends_on.clear();
        } else if node.resolved.is_none() {
            node.rule = ResolutionRule::InferredFrom {
                recipe: ExprRecipe::Literal(RosyType::DA()),
                reason: format!("{stmt} dest"),
            };
        }
    }
}

/// The arguments of a DA statement whose argument list differs between
/// COSY syntax (`.fox`) and Rosy syntax (`.rosy`): DADER, DASCL, DASGN,
/// DANORO, DANORS. Returns them and whether they are COSY's form. A `.fox`
/// file must use COSY's argument list and a `.rosy` file Rosy's, since
/// the same name computes different things in the two (rosy-team/rosy#123
/// finding 36).
pub(crate) fn cosy_or_rosy_args(
    pair: pest::iterators::Pair<crate::ast::Rule>,
    stmt: &str,
    rosy_form: &str,
    cosy_form: &str,
) -> anyhow::Result<(Vec<Expr>, bool)> {
    use crate::ast::FromRule;
    let mut args = Vec::new();
    for p in pair.into_inner() {
        if p.as_rule() == crate::ast::Rule::semicolon {
            continue;
        }
        let e = Expr::from_rule(p)
            .map_err(|e| e.context(format!("...while building an argument of {stmt}")))?
            .ok_or_else(|| anyhow::anyhow!("Expected an expression argument in {stmt}"))?;
        args.push(e);
    }
    let count = |form: &str| form.split_whitespace().count() - 1;
    let cosy = syntax_config::is_cosy_syntax();
    let (want, form, other) = if cosy {
        (count(cosy_form), cosy_form, rosy_form)
    } else {
        (count(rosy_form), rosy_form, cosy_form)
    };
    if args.len() != want {
        let (here, there) = if cosy {
            ("COSY syntax (.fox)", "Rosy syntax (.rosy)")
        } else {
            ("Rosy syntax (.rosy)", "COSY syntax (.fox)")
        };
        anyhow::bail!(
            "{stmt} in {here} takes {want} argument{s}: `{form};` (got {got}). \
             `{other};` is its form in {there}",
            s = if want == 1 { "" } else { "s" },
            got = args.len(),
        );
    }
    Ok((args, cosy))
}

/// A `&mut` to a procedure's output argument. COSY passes an array
/// element (`G(2)`) by value, so a procedure's result written to one is
/// lost and the element keeps its value (Intel COSY 10.2, probe
/// fx_daforms_elem.fox: `DADER 1 F GA(2)` leaves GA(2) as it was); the
/// element becomes a temporary here too.
pub(crate) fn output_mut_ref(
    dest: &Expr,
    what: &str,
    stmt: &str,
    context: &mut crate::transpile::TranspilationInputContext,
    requested_variables: &mut std::collections::BTreeSet<String>,
) -> Result<String, Vec<anyhow::Error>> {
    Ok(transpile_arg(dest, what, stmt, context, requested_variables)?.as_mut_ref())
}

/// Transpile one argument of a DA statement, collecting its requested
/// variables.
pub(crate) fn transpile_arg(
    e: &Expr,
    what: &str,
    stmt: &str,
    context: &mut crate::transpile::TranspilationInputContext,
    requested_variables: &mut std::collections::BTreeSet<String>,
) -> Result<crate::transpile::TranspilationOutput, Vec<anyhow::Error>> {
    use crate::transpile::Transpile;
    let out = e.transpile(context).map_err(|err| {
        crate::transpile::add_context_to_all(err, format!("...while transpiling {what} in {stmt}"))
    })?;
    requested_variables.extend(out.requested_variables.iter().cloned());
    Ok(out)
}

/// COSY's `DANORO F i m C N;` / `DANORS F i m C N;` (`.fox` files).
#[derive(Debug)]
pub struct DanormCosyArgs {
    pub da_expr: Expr,
    pub index_expr: Expr,
    pub size_expr: Expr,
    pub norms_expr: Expr,
    pub highest_expr: Expr,
}

impl DanormCosyArgs {
    pub(crate) fn from_args(args: Vec<Expr>, stmt: &str) -> anyhow::Result<Self> {
        use anyhow::Context;
        let mut args = args.into_iter();
        let mut next = |what: &str| {
            args.next()
                .with_context(|| format!("Missing {what} in {stmt}"))
        };
        Ok(Self {
            da_expr: next("F")?,
            index_expr: next("i")?,
            size_expr: next("m")?,
            norms_expr: next("C")?,
            highest_expr: next("N")?,
        })
    }

    /// The call to `rosy_danoro_cosy` / `rosy_danors_cosy`.
    pub(crate) fn transpile(
        &self,
        stmt: &str,
        runtime_fn: &str,
        context: &mut crate::transpile::TranspilationInputContext,
        requested_variables: &mut std::collections::BTreeSet<String>,
    ) -> Result<String, Vec<anyhow::Error>> {
        let r = requested_variables;
        let da_output = transpile_arg(&self.da_expr, "F", stmt, context, r)?;
        let index_output = transpile_arg(&self.index_expr, "i", stmt, context, r)?;
        let size_output = transpile_arg(&self.size_expr, "m", stmt, context, r)?;
        let norms_mut = output_mut_ref(&self.norms_expr, "C", stmt, context, r)?;
        let highest_mut = output_mut_ref(&self.highest_expr, "N", stmt, context, r)?;
        Ok(format!(
            "{{ let __danorm_in = rosy_lib::DaCdSrc::da_cd_value({}); rosy_lib::core::da_ops::{runtime_fn}(&__danorm_in, rosy_as_f64(&({})), rosy_as_f64(&({})), {}, {})?; }}",
            da_output.as_ref(),
            index_output.as_value(),
            size_output.as_value(),
            norms_mut,
            highest_mut,
        ))
    }
}

#[cfg(test)]
mod cosy_or_rosy_form_tests {
    use crate::ast;
    use crate::program::{IncludeTracker, Program, syntax_config};
    use std::path::Path;

    /// Build the AST of `src` read from `file`; the error text if it fails.
    fn build(file: &str, src: &str) -> Result<(), String> {
        syntax_config::with_path(Some(Path::new(file)), || {
            let pair = ast::parse_source(src)
                .map_err(|e| format!("parse: {e}"))?
                .next()
                .unwrap();
            Program::from_rule_with_includes(
                pair,
                Some(Path::new(file)),
                &mut IncludeTracker::default(),
            )
            .map(|_| ())
            .map_err(|e| format!("{e:#}"))
        })
    }

    const FOX_HEAD: &str = "BEGIN; VARIABLE NM 1; VARIABLE F 200; VARIABLE G 200; \
        VARIABLE C 1 6; VARIABLE N 1; DAINI 4 3 0 NM; F := 1 + DA(1);";
    const ROSY_HEAD: &str = "BEGIN; VARIABLE (DA) F; VARIABLE (RE 6) C; VARIABLE (RE) N; \
        VARIABLE (DA) G; OV 4 3 0; F := 1 + DA(1);";

    // Each statement in COSY's form, then in Rosy's form.
    const FORMS: [(&str, &str, &str); 5] = [
        ("DADER", "DADER 1 F G;", "DADER F 1;"),
        ("DASCL", "DASCL F 1 2 G;", "DASCL F 2;"),
        ("DASGN", "DASGN F 3 C G;", "DASGN F;"),
        ("DANORO", "DANORO F 1 6 C N;", "DANORO F;"),
        ("DANORS", "DANORS F 1 6 C N;", "DANORS F 0.5;"),
    ];

    #[test]
    fn fox_takes_cosy_forms_only() {
        for (name, cosy, rosy) in FORMS {
            build("t.fox", &format!("{FOX_HEAD} {cosy} END;"))
                .unwrap_or_else(|e| panic!("{name} COSY form in .fox: {e}"));
            let err = build("t.fox", &format!("{FOX_HEAD} {rosy} END;")).unwrap_err();
            assert!(
                err.contains(&format!("{name} in COSY syntax (.fox) takes")),
                "{name}: {err}"
            );
        }
    }

    #[test]
    fn rosy_takes_rosy_forms_only() {
        for (name, cosy, rosy) in FORMS {
            build("t.rosy", &format!("{ROSY_HEAD} {rosy} END;"))
                .unwrap_or_else(|e| panic!("{name} Rosy form in .rosy: {e}"));
            let err = build("t.rosy", &format!("{ROSY_HEAD} {cosy} END;")).unwrap_err();
            assert!(
                err.contains(&format!("{name} in Rosy syntax (.rosy) takes")),
                "{name}: {err}"
            );
        }
    }

    /// The count is exact: one argument too many or too few is rejected.
    #[test]
    fn fox_rejects_one_off_counts() {
        for src in [
            "DADER 1 F G G;",
            "DASCL F 1 2;",
            "DASGN F 3 C G G;",
            "DANORO F 1 6 C;",
            "DANORS F 1 6 C N N;",
        ] {
            let err = build("t.fox", &format!("{FOX_HEAD} {src} END;")).unwrap_err();
            assert!(err.contains("in COSY syntax (.fox) takes"), "{src}: {err}");
        }
    }
}
