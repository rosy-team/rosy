//! # Transpilation Engine
//!
//! Core traits and context types for converting the Rosy AST into Rust source code.
//!
//! ## Key Traits
//!
//! | Trait | Purpose |
//! |-------|---------|
//! | [`Transpile`] | Converts an AST node to a Rust code string |
//! | [`TranspileableStatement`] | Represents a statement node that can be transpiled |
//! | [`TranspileableExpr`] | Represents an expression node that can be transpiled |
//!
//! ## Context
//!
//! [`TranspilationInputContext`] tracks variable scope, function/procedure
//! signatures, and closure-captured variables during transpilation.
//!
//! ## Error Handling
//!
//! Transpilation returns `Result<TranspilationOutput, Vec<Error>>` to
//! accumulate multiple errors before failing. Use `.context()` to add
//! breadcrumbs for error diagnostics.

use crate::{
    compiler::name_map::NameMap,
    program::statements::SourceLocation,
    resolve::{ExprRecipe, ScopeContext, TypeResolver, TypeSlot},
    syntax_config,
};
use anyhow::{Error, Result};
use rosy_lib::{RosyBaseType, RosyType};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

pub trait TranspileableStatement: Transpile {
    fn register_typeslot_declaration(
        &self,
        _resolver: &mut TypeResolver,
        _ctx: &mut ScopeContext,
        _source_location: SourceLocation,
    ) -> Option<Result<()>> {
        None
    }
    fn wire_inference_edges(
        &self,
        _resolver: &mut TypeResolver,
        _ctx: &mut ScopeContext,
        _source_location: SourceLocation,
    ) -> Option<Result<()>> {
        None
    }
    fn hydrate_resolved_types(
        &mut self,
        _resolver: &TypeResolver,
        _current_scope: &[String],
    ) -> Option<Result<()>> {
        None
    }
}
pub trait TranspileableExpr: Transpile {
    fn type_of(&self, context: &TranspilationInputContext) -> Result<RosyType>;
    fn discover_expr_function_calls(
        &self,
        _resolver: &mut TypeResolver,
        _ctx: &ScopeContext,
    ) -> Option<Result<()>> {
        None
    }
    fn build_expr_recipe(
        &self,
        resolver: &TypeResolver,
        ctx: &ScopeContext,
        deps: &mut HashSet<TypeSlot>,
    ) -> ExprRecipe;
    /// Returns Some(name) if this expression is a bare variable reference (no indices).
    /// Used by optimizations that detect self-referential patterns like `X := X & val`.
    fn as_bare_variable_name(&self) -> Option<&str> {
        None
    }
    /// Optimization: if this expression is `target & expr` (bare or indexed),
    /// append in-place onto `dest` instead of clone + concat + assign.
    fn try_inplace_append(
        &self,
        _target_var: &str,
        _target_indices: &[String],
        _dest: &str,
        _context: &mut TranspilationInputContext,
    ) -> Option<Result<TranspilationOutput, Vec<Error>>> {
        None
    }
}
pub trait Transpile: std::fmt::Debug {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>>;
}

#[derive(Debug, Clone, PartialEq)]
pub enum VariableScope {
    Local,
    Arg,
    Higher,
}
#[derive(Debug, Clone)]
pub struct VariableData {
    pub name: String,
    pub r#type: RosyType,
    /// COSY `VARIABLE name <mem> <dims...>` array rank.
    /// `Some(0)` is a scalar cell (the memory size is not a dimension).
    /// `None` is an argument or loop index, which COSY will index if the
    /// caller passed an array.
    pub declared_dims: Option<usize>,
}
#[derive(Debug, Clone)]
pub struct ScopedVariableData {
    pub scope: VariableScope,
    pub data: VariableData,
}
#[derive(Debug, Clone)]
pub struct TranspilationInputFunctionContext {
    pub return_type: RosyType,
    pub args: Vec<VariableData>,
    pub requested_variables: BTreeSet<String>,
    pub requested_types: HashMap<String, RosyType>,
    /// Parent local that shadows a different outer cell. Threaded as `__loc_<name>`.
    pub loc_shadows: BTreeMap<String, RosyType>,
    /// Capture named the visible same-type shadow, not the outer cell.
    /// Set for a procedure or function nested under that shadow.
    pub inner_shadows: BTreeSet<String>,
    /// Identifies this declaration in the [`AliasRegistry`].
    pub decl_id: String,
}
#[derive(Debug, Clone)]
pub struct TranspilationInputProcedureContext {
    pub args: Vec<VariableData>,
    pub requested_variables: BTreeSet<String>,
    pub requested_types: HashMap<String, RosyType>,
    /// Parent local that shadows a different outer cell. Threaded as `__loc_<name>`.
    pub loc_shadows: BTreeMap<String, RosyType>,
    /// Capture named the visible same-type shadow, not the outer cell.
    pub inner_shadows: BTreeSet<String>,
    /// Defined in a `.fox` file, so the rust fn is `__proc_<name>`.
    pub cosy_syntax: bool,
    /// Identifies this declaration in the [`AliasRegistry`].
    pub decl_id: String,
}

/// Where one formal argument of an alias variant lives.
///
/// COSY passes variables by reference, so a call that names one variable
/// twice (`P X X`), or passes a global the routine also reaches (`Q G`
/// where Q, or a routine it calls, uses G), binds two names to one cell.
/// Rust forbids two `&mut` to one cell, so such a call goes to a variant of
/// the routine whose body spells the second name as the first: one rust
/// parameter, two COSY names, every write visible through both at once.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AliasTarget {
    /// The formal keeps its own parameter.
    Own,
    /// The formal is the same cell as this earlier formal (0-based).
    Formal(usize),
    /// The formal is the same cell as this captured variable (its name in
    /// the routine's `requested_variables`).
    Capture(String),
}

/// One [`AliasTarget`] per formal argument.
pub type AliasPattern = Vec<AliasTarget>;

/// Suffix of the variant's rust name: `__alias_n_f0` for `P X X`,
/// `__alias_cG` for `Q G` with G captured.
pub fn alias_suffix(pattern: &AliasPattern) -> String {
    let parts: Vec<String> = pattern
        .iter()
        .map(|t| match t {
            AliasTarget::Own => "n".to_string(),
            AliasTarget::Formal(j) => format!("f{j}"),
            AliasTarget::Capture(c) => format!("c{c}"),
        })
        .collect();
    format!("__alias_{}", parts.join("_"))
}

/// Alias variants asked for by call sites and emitted by declarations.
///
/// A call site sees the aliasing, a declaration emits the code, and the
/// call comes after the declaration. So the program is transpiled again
/// while call sites keep asking for new variants ([`Self::end_pass`]):
/// a call uses a variant only once its declaration has emitted it, and
/// falls back to copy-in/copy-out otherwise. A program without aliased
/// calls is transpiled once.
#[derive(Debug, Default)]
pub struct AliasRegistry {
    /// Declaration id -> patterns call sites asked for.
    requested: BTreeMap<String, BTreeSet<AliasPattern>>,
    requested_count: usize,
    requested_at_pass_start: usize,
    emitted_prev: BTreeSet<(String, AliasPattern)>,
    emitted_cur: BTreeSet<(String, AliasPattern)>,
    /// Asked for on this pass before its declaration emitted it.
    denied: BTreeSet<(String, AliasPattern)>,
    passes: usize,
}

impl AliasRegistry {
    /// A call site needs this variant. Returns whether the declaration
    /// has emitted it, on this pass (it comes before the call) or the
    /// previous one (a recursive call inside the routine's own body), so
    /// the call may use it.
    pub fn request(&mut self, decl_id: &str, pattern: &AliasPattern) -> bool {
        if self
            .requested
            .entry(decl_id.to_string())
            .or_default()
            .insert(pattern.clone())
        {
            self.requested_count += 1;
        }
        let key = (decl_id.to_string(), pattern.clone());
        let emitted = self.emitted_cur.contains(&key) || self.emitted_prev.contains(&key);
        if !emitted {
            self.denied.insert(key);
        }
        emitted
    }

    /// Patterns call sites asked for this declaration.
    pub fn requested_for(&self, decl_id: &str) -> Vec<AliasPattern> {
        self.requested
            .get(decl_id)
            .map(|s| s.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// The declaration emitted this variant on the current pass.
    pub fn mark_emitted(&mut self, decl_id: &str, pattern: &AliasPattern) {
        self.emitted_cur
            .insert((decl_id.to_string(), pattern.clone()));
    }

    /// Finish one pass. True when another pass is needed: a call asked
    /// for a new variant, or fell back for one that was emitted later in
    /// the pass. Otherwise every call this pass named a variant the pass
    /// emitted (variants only accumulate), so its output is final.
    pub fn end_pass(&mut self) -> bool {
        let again = self.requested_count != self.requested_at_pass_start
            || self.denied.iter().any(|k| self.emitted_cur.contains(k));
        self.requested_at_pass_start = self.requested_count;
        self.emitted_prev = std::mem::take(&mut self.emitted_cur);
        self.denied.clear();
        self.passes += 1;
        again
    }

    /// Passes finished so far.
    pub fn passes(&self) -> usize {
        self.passes
    }
}

/// A formal of type `formal` can share a cell of type `root`: the same
/// type, or two scalars one of which is untyped (ANY). In the variant the
/// formal takes the root's type. Both formals were handed the same
/// variable, so a type inferred from call sites can differ only by being
/// ANY where another call passed something else; an ANY root holds the
/// cell's value whatever it is, and an ANY formal on a typed root is what
/// the call would convert back to that type anyway. A real given to a
/// formal declared DA (a converted copy, in `.rosy`) or an array against a
/// scalar can't share one cell, so the call keeps copy-in/copy-out.
pub fn alias_type_ok(formal: &RosyType, root: &RosyType) -> bool {
    formal == root
        || (formal.dimensions == 0 && root.dimensions == 0 && (formal.is_any() || root.is_any()))
}

#[cfg(test)]
mod alias_tests {
    use super::*;

    fn arr(t: RosyType, dims: usize) -> RosyType {
        RosyType {
            dimensions: dims,
            ..t
        }
    }

    #[test]
    fn alias_type_ok_same_type_or_any_scalar() {
        let (re, st, da, any) = (
            RosyType::RE(),
            RosyType::ST(),
            RosyType::DA(),
            RosyType::ANY(),
        );
        assert!(alias_type_ok(&re, &re));
        assert!(alias_type_ok(&arr(re, 1), &arr(re, 1)));
        assert!(alias_type_ok(&any, &re));
        assert!(alias_type_ok(&re, &any));
        assert!(alias_type_ok(&any, &st));
        assert!(!alias_type_ok(&da, &re));
        assert!(!alias_type_ok(&st, &re));
        assert!(!alias_type_ok(&any, &arr(re, 1)));
        assert!(!alias_type_ok(&arr(re, 1), &any));
        assert!(!alias_type_ok(&arr(any, 1), &re));
        assert!(!alias_type_ok(&re, &arr(any, 1)));
    }

    /// An array element as an output is a temporary copy; everything else
    /// is the variable itself, as before (rosy-team/rosy#123 finding 61).
    #[test]
    fn output_places_copy_only_elements() {
        let out = |ser: &str, value_kind, element: Option<&str>| TranspilationOutput {
            serialization: ser.to_string(),
            value_kind,
            element: element.map(|source| ElementArg {
                statement: "STCRE".to_string(),
                source: source.to_string(),
            }),
            ..Default::default()
        };
        let local = out("X", ValueKind::Owned, None);
        let shared = out("&X", ValueKind::Ref, None);
        let arg = out("X", ValueKind::Ref, None);
        let elem = out("rosy_get(&(Z), I, \"Z\")", ValueKind::Owned, Some("Z(I)"));
        assert_eq!(local.as_place(), "X");
        assert_eq!(shared.as_place(), "X");
        assert_eq!(arg.as_place(), "*X");
        assert_eq!(local.as_mut_ref(), "&mut X");
        assert_eq!(arg.as_mut_ref(), "&mut *X");
        let copy = "rosy_lib::strict::element_copy(rosy_get(&(Z), I, \"Z\"), \"STCRE\", \"Z(I)\")";
        assert_eq!(elem.as_place(), format!("(*&mut {copy})"));
        assert_eq!(elem.as_mut_ref(), format!("&mut {copy}"));
        assert_eq!(elem.as_mut_array_ref(), format!("&mut vec![{copy}]"));
        assert_eq!(local.as_mut_array_ref(), "&mut X");
        assert_eq!(arg.as_mut_array_ref(), "&mut *X");
        // Reading an element is unchanged.
        assert_eq!(elem.as_value(), "rosy_get(&(Z), I, \"Z\")");
    }

    fn ctx_with(vars: &[(&str, RosyType)]) -> TranspilationInputContext {
        let mut ctx = TranspilationInputContext::default();
        for (name, ty) in vars {
            ctx.variables.insert(
                name.to_string(),
                ScopedVariableData {
                    scope: VariableScope::Local,
                    data: VariableData {
                        name: name.to_string(),
                        r#type: *ty,
                        declared_dims: Some(0),
                    },
                },
            );
        }
        ctx
    }

    fn formals(tys: &[RosyType]) -> Vec<VariableData> {
        tys.iter()
            .enumerate()
            .map(|(i, ty)| VariableData {
                name: format!("F{i}"),
                r#type: *ty,
                declared_dims: None,
            })
            .collect()
    }

    fn args(srcs: &[&str]) -> Vec<crate::program::expressions::Expr> {
        use crate::ast::{CosyParser, FromRule, Rule};
        use pest::Parser;
        srcs.iter()
            .map(|src| {
                let pair = CosyParser::parse(Rule::expr, src).unwrap().next().unwrap();
                crate::program::expressions::Expr::from_rule(pair)
                    .unwrap()
                    .unwrap()
            })
            .collect()
    }

    #[test]
    fn detect_alias_pattern_duplicate_arguments() {
        let (re, da, any) = (RosyType::RE(), RosyType::DA(), RosyType::ANY());
        let ctx = ctx_with(&[("X", re), ("Y", re)]);
        let none = BTreeSet::new();
        let detect = |tys: &[RosyType], srcs: &[&str]| {
            detect_alias_pattern(
                &ctx,
                &none,
                &HashMap::new(),
                &none,
                &formals(tys),
                &args(srcs),
            )
        };
        use AliasTarget::*;
        assert_eq!(detect(&[re, re], &["X", "Y"]), None);
        assert_eq!(detect(&[re, re], &["X", "X"]), Some(vec![Own, Formal(0)]));
        assert_eq!(
            detect(&[re, re, re], &["Y", "X", "X"]),
            Some(vec![Own, Own, Formal(1)])
        );
        // An ANY formal shares a typed one, and the other way round.
        assert_eq!(detect(&[any, re], &["X", "X"]), Some(vec![Own, Formal(0)]));
        assert_eq!(detect(&[re, any], &["X", "X"]), Some(vec![Own, Formal(0)]));
        // A real given to a DA formal is a converted copy: no variant.
        assert_eq!(detect(&[re, da], &["X", "X"]), None);
        // An array element is a value, not the variable.
        assert_eq!(detect(&[re, re], &["X", "X(1)"]), None);
    }

    #[test]
    fn detect_alias_pattern_captured_global() {
        let re = RosyType::RE();
        let ctx = ctx_with(&[("G", re), ("X", re)]);
        let caps: BTreeSet<String> = ["G".to_string()].into();
        let none = BTreeSet::new();
        let detect = |cap_ty: RosyType, srcs: &[&str]| {
            let types: HashMap<String, RosyType> = [("G".to_string(), cap_ty)].into();
            detect_alias_pattern(&ctx, &caps, &types, &none, &formals(&[re]), &args(srcs))
        };
        assert_eq!(
            detect(re, &["G"]),
            Some(vec![AliasTarget::Capture("G".to_string())])
        );
        assert_eq!(detect(re, &["X"]), None);
        // The callee sees G with another type, so the call passes G
        // through a conversion temp: the formal can't share it.
        assert_eq!(detect(RosyType::ANY(), &["G"]), None);
    }

    /// `P Z K` where P captures both: Z (an array) can't share the scalar
    /// formal, K still shares the second one.
    #[test]
    fn detect_alias_pattern_keeps_the_names_that_can_share() {
        let (re, any) = (RosyType::RE(), RosyType::ANY());
        let arr = RosyType {
            dimensions: 1,
            ..any
        };
        let ctx = ctx_with(&[("Z", arr), ("K", re), ("X", re)]);
        let caps: BTreeSet<String> = ["Z".to_string(), "K".to_string()].into();
        let types: HashMap<String, RosyType> =
            [("Z".to_string(), arr), ("K".to_string(), re)].into();
        let none = BTreeSet::new();
        let detect = |tys: &[RosyType], srcs: &[&str]| {
            detect_alias_pattern(&ctx, &caps, &types, &none, &formals(tys), &args(srcs))
        };
        use AliasTarget::*;
        assert_eq!(
            detect(&[any, any], &["Z", "K"]),
            Some(vec![Own, Capture("K".to_string())])
        );
        assert_eq!(detect(&[any, any], &["Z", "X"]), None);
        // An unshareable earlier pair (a real given to a DA formal) leaves
        // a later pair shared.
        let da = RosyType::DA();
        assert_eq!(
            detect(&[re, da, re, re], &["X", "X", "K", "Z"]),
            Some(vec![Own, Own, Capture("K".to_string()), Own])
        );
    }

    #[test]
    fn alias_registry_passes() {
        let p = vec![AliasTarget::Own, AliasTarget::Formal(0)];
        let mut r = AliasRegistry::default();
        // Pass 1: asked for, not emitted yet.
        assert!(!r.request("/P:P", &p));
        assert_eq!(r.requested_for("/P:P"), vec![p.clone()]);
        assert!(r.end_pass(), "a new request needs another pass");
        // Pass 2: the declaration emits it before the call uses it.
        r.mark_emitted("/P:P", &p);
        assert!(r.request("/P:P", &p));
        assert!(!r.end_pass(), "nothing new: pass 2 is final");
        // Pass 3: a recursive call (inside the body, before the variant is
        // emitted again) may use last pass's variant.
        assert!(r.request("/P:P", &p));
        r.mark_emitted("/P:P", &p);
        assert!(!r.end_pass());
        assert_eq!(r.passes(), 3);
    }

    #[test]
    fn alias_registry_reruns_when_a_call_fell_back_for_a_variant_emitted_later() {
        let p = vec![AliasTarget::Own, AliasTarget::Own, AliasTarget::Formal(1)];
        let mut r = AliasRegistry::default();
        assert!(!r.request("/P:R", &p));
        assert!(r.end_pass());
        // The recursive call comes first and falls back; the variant is
        // emitted after the body.
        assert!(!r.request("/P:R", &p));
        r.mark_emitted("/P:R", &p);
        assert!(r.end_pass(), "the fallen-back call can use it next pass");
        assert!(r.request("/P:R", &p));
        r.mark_emitted("/P:R", &p);
        assert!(!r.end_pass());
    }
}

/// The body context of an alias variant: `base` is the routine's inner
/// context just before its body (formals inserted), and each aliased
/// formal is respelled as the Rust name of the cell it shares: the root
/// formal's name, or the parameter of the captured variable (whose type,
/// from `capture_types`, it takes). The call site built `pattern` with
/// [`detect_alias_pattern`], so a `Formal(j)` root is an earlier formal
/// that keeps its own parameter, a `Capture(c)` root is one of the
/// routine's captures, and the types pass [`alias_type_ok`].
///
/// `None` (the call keeps copy-in/copy-out) when an aliased formal
/// shadows an outer variable: such a formal is always spelled
/// `__loc_<name>` (the outer cell keeps `<name>` for the callees that use
/// it), so it can't be respelled as another cell.
pub fn alias_variant_context(
    base: &TranspilationInputContext,
    formals: &[VariableData],
    capture_types: &HashMap<String, RosyType>,
    pattern: &AliasPattern,
) -> Option<TranspilationInputContext> {
    let mut ctx = base.clone();
    for (i, target) in pattern.iter().enumerate() {
        let formal = formals.get(i)?;
        let (rust, r#type) = match target {
            AliasTarget::Own => continue,
            AliasTarget::Formal(j) => {
                let root = formals.get(*j)?;
                (base.rust_ident(&root.name), root.r#type)
            }
            AliasTarget::Capture(c) => (base.capture_param_name(c), *capture_types.get(c)?),
        };
        if base.outer_bindings.contains_key(&formal.name) {
            return None;
        }
        ctx.variables.insert(
            formal.name.clone(),
            ScopedVariableData {
                scope: VariableScope::Arg,
                data: VariableData {
                    name: rust,
                    r#type,
                    ..formal.clone()
                },
            },
        );
    }
    Some(ctx)
}

/// The alias pattern of a call, if it binds one cell to two names that a
/// variant can share: an argument that is the same variable as an earlier
/// argument, or as a variable the routine captures. The later names must
/// be able to take the first one's type ([`alias_type_ok`]). A root
/// argument is passed as it would be alone (directly, or through one
/// conversion temp written back after the call); a captured root must be
/// passed directly. The variant reaches the root through every name.
/// A name whose root can't be shared stays [`AliasTarget::Own`] and keeps
/// copy-in/copy-out at the call; `None` when no name is shared.
pub fn detect_alias_pattern<E: TranspileableExpr>(
    context: &TranspilationInputContext,
    captures: &BTreeSet<String>,
    capture_types: &HashMap<String, RosyType>,
    inner_shadows: &BTreeSet<String>,
    formals: &[VariableData],
    args: &[E],
) -> Option<AliasPattern> {
    if formals.len() != args.len() {
        return None;
    }
    // rust cell -> (where the variant keeps it, its type), or None when
    // the cell can't be shared.
    let mut roots: HashMap<String, Option<(AliasTarget, RosyType)>> = HashMap::new();
    for var in captures {
        if var == crate::transpile::MPI_CONTEXT_KEY {
            continue;
        }
        let Some(cell) = context.variables.get(var) else {
            continue;
        };
        let child_ty = capture_types.get(var).cloned().unwrap_or(cell.data.r#type);
        let use_outer = context.pass_outer_cell(var, &child_ty, inner_shadows);
        let rust = if use_outer {
            // Spelled as capture_param_name spells it (keyword escaping).
            TranspilationInputContext::escape_ident(
                context
                    .outer_bindings
                    .get(var)
                    .map(|o| o.data.name.clone())
                    .unwrap_or_else(|| var.clone()),
            )
        } else {
            context.rust_ident(var)
        };
        // Passed directly (not through a conversion temp).
        let shareable = cell.data.r#type.as_rust_type() == child_ty.as_rust_type();
        roots
            .entry(rust)
            .or_insert_with(|| shareable.then(|| (AliasTarget::Capture(var.clone()), child_ty)));
    }
    let mut pattern = vec![AliasTarget::Own; args.len()];
    let mut aliased = false;
    for (i, arg) in args.iter().enumerate() {
        let Some(name) = arg.as_bare_variable_name() else {
            continue;
        };
        if !context.variables.contains_key(name) {
            continue;
        }
        let expected = formals[i].r#type;
        let rust = context.rust_ident(name);
        match roots.get(&rust) {
            Some(Some((target, ty))) if alias_type_ok(&expected, ty) => {
                pattern[i] = target.clone();
                aliased = true;
            }
            // This name can't share its cell (`P Z K` with Z an array given
            // to a scalar formal): it keeps copy-in/copy-out, but the other
            // names of the call still share theirs (K, captured by P).
            Some(_) => {}
            None => {
                roots.insert(rust, Some((AliasTarget::Formal(i), expected)));
            }
        }
    }
    aliased.then_some(pattern)
}
#[derive(Default, Clone)]
pub struct TranspilationInputContext {
    pub variables: NameMap<ScopedVariableData>,
    pub functions: NameMap<TranspilationInputFunctionContext>,
    pub procedures: NameMap<TranspilationInputProcedureContext>,
    pub in_loop: bool,
    /// True inside IF/ELSEIF/ELSE rust blocks. Locals may be redeclared
    /// (shadowed) without treating the parent binding as a captured Higher ref.
    pub in_block: bool,
    /// Higher bindings hidden by a local of the same name. RK's step `H`
    /// shadows the global curvature `H`; ODE/POTFLD still need the outer one.
    pub outer_bindings: NameMap<ScopedVariableData>,
    /// Set while emitting COSY `PROCEDURE RK`, whose local step `H` must not
    /// hide the global curvature `H` captured by ODE/POTFLD.
    pub split_rk_h: bool,
    /// Enclosing procedures and functions, `/P:OUTER/F:G`: prefix of a
    /// declaration's [`AliasRegistry`] id.
    pub decl_path: String,
    /// Shared by every clone of the context (see [`AliasRegistry`]).
    pub aliases: Rc<RefCell<AliasRegistry>>,
    /// Declaration ids of the routines called so far, shared by every
    /// clone. A routine whose body calls itself (directly, or through a
    /// routine nested in it) transpiled that call before its own captures
    /// were known; it checks this set and transpiles its body again (see
    /// [`Self::note_call`]).
    pub called_decls: Rc<RefCell<BTreeSet<String>>>,
    /// Keyword of the statement being transpiled (`STCRE`, `DAPEE`, ...),
    /// named in the strict-mode report of [`ElementArg`].
    pub statement: String,
}

/// Rust keywords (strict, reserved, and edition-2024 `gen`) plus the
/// prelude variants a `let` cannot bind. See `escape_ident`.
const RUST_RESERVED_IDENTS: &[&str] = &[
    "as",
    "async",
    "await",
    "break",
    "const",
    "continue",
    "crate",
    "dyn",
    "else",
    "enum",
    "extern",
    "false",
    "fn",
    "for",
    "gen",
    "if",
    "impl",
    "in",
    "let",
    "loop",
    "match",
    "mod",
    "move",
    "mut",
    "pub",
    "ref",
    "return",
    "self",
    "Self",
    "static",
    "struct",
    "super",
    "trait",
    "true",
    "type",
    "unsafe",
    "use",
    "where",
    "while",
    "abstract",
    "become",
    "box",
    "do",
    "final",
    "macro",
    "override",
    "priv",
    "try",
    "typeof",
    "unsized",
    "virtual",
    "yield",
    "union",
    "Some",
    "None",
    "Ok",
    "Err",
    // Bindings of the generated program (output_template/main.rs).
    "rosy_mpi_context",
    "rosy_mpi_context_inner",
    "rosy_elapsed_seconds",
];

/// `requested_variables` key of the MPI context the generated program
/// threads through procedures (bound as `rosy_mpi_context`). A space can't
/// occur in a COSY name, so a user variable called `rosy_mpi_context` no
/// longer collides with it (rosy-team/rosy#123 finding 52).
pub const MPI_CONTEXT_KEY: &str = "rosy mpi context";

impl TranspilationInputContext {
    /// A call site calls the routine `decl_id`. `RECQ N-1 A` inside RECQ
    /// is transpiled while RECQ's captured globals are still unknown, so it
    /// would pass none (rosy-team/rosy#123 finding 57): the declaration
    /// looks for its own id here after its body and, if found, transpiles
    /// the body again with the captures it now knows.
    pub fn note_call(&self, decl_id: &str) {
        self.called_decls.borrow_mut().insert(decl_id.to_string());
    }

    /// Forget calls of `decl_id` before its body is transpiled, and tell
    /// afterwards whether the body called it ([`Self::note_call`]).
    pub fn take_call(&self, decl_id: &str) -> bool {
        self.called_decls.borrow_mut().remove(decl_id)
    }

    /// Find a case-insensitive match for `name` among the given candidates.
    /// Returns a hint string like " (did you mean 'FOO'? Rosy is case-sensitive)" or empty.
    pub fn case_hint<'a>(name: &str, mut candidates: impl Iterator<Item = &'a String>) -> String {
        let name_upper = name.to_uppercase();
        candidates
            .find(|c| c.to_uppercase() == name_upper && *c != name)
            .map(|c| format!(" (did you mean '{}'? Rosy is case-sensitive)", c))
            .unwrap_or_default()
    }

    /// Hint for an undeclared variable name.
    pub fn variable_hint(&self, name: &str) -> String {
        Self::case_hint(name, self.variables.keys())
    }

    /// Hint for an undeclared procedure name.
    pub fn procedure_hint(&self, name: &str) -> String {
        Self::case_hint(name, self.procedures.keys())
    }

    /// Hint for an undeclared function name.
    pub fn function_hint(&self, name: &str) -> String {
        Self::case_hint(name, self.functions.keys())
    }

    pub fn loc_ident(name: &str) -> String {
        format!("__loc_{name}")
    }

    /// A user variable spelled like a Rust keyword (`fn`, `match`, `self`)
    /// or a prelude variant (`Some`, `None`, `Ok`, `Err`) can't be a Rust
    /// binding; it is emitted as `__kw_<name>` (rosy-team/rosy#123
    /// finding 52). Other names pass through.
    pub fn escape_ident(name: String) -> String {
        if RUST_RESERVED_IDENTS.contains(&name.as_str()) {
            format!("__kw_{name}")
        } else {
            name
        }
    }

    /// Local/arg that shadows an outer binding. Keep both: callee captures
    /// still receive the outer cell (COSY WRAP A / USEA writing global A).
    /// COSY RK's step `H` vs global curvature `H` is the same pattern even when
    /// both are `f64`.
    pub fn uses_loc_ident(&self, name: &str) -> bool {
        let is_step_h = if syntax_config::is_cosy_syntax() {
            name.eq_ignore_ascii_case("H")
        } else {
            name == "H"
        };
        if self.split_rk_h
            && is_step_h
            && self
                .variables
                .get(name)
                .is_some_and(|v| v.scope == VariableScope::Local)
        {
            return true;
        }
        let Some(cur) = self.variables.get(name) else {
            return false;
        };
        let Some(outer) = self.outer_bindings.get(name) else {
            return false;
        };
        if matches!(cur.scope, VariableScope::Local | VariableScope::Arg) {
            return true;
        }
        // Nested procedure: the parent's local still shadows a different
        // outer cell. Keep the outer name (`A`) and the shadow (`__loc_A`).
        cur.scope == VariableScope::Higher
            && cur.data.r#type.as_rust_type() != outer.data.r#type.as_rust_type()
    }

    /// Shadow living in a parent, so this fn must take it as `__loc_<name>`.
    pub fn higher_shadow_type(&self, name: &str) -> Option<RosyType> {
        if !self.uses_loc_ident(name) {
            return None;
        }
        let cur = self.variables.get(name)?;
        if cur.scope != VariableScope::Higher {
            return None;
        }
        Some(cur.data.r#type)
    }

    /// COSY RK names its step `H`, same as global curvature. Keep both.
    /// Typed rosy locals that shadow a fox cell of the same name also split.
    pub fn rust_ident(&self, name: &str) -> String {
        // Emit the declaration's spelling. A `.fox` use may differ in case.
        let declared = self
            .variables
            .get(name)
            .map(|v| v.data.name.as_str())
            .unwrap_or(name);
        if self.uses_loc_ident(name) {
            Self::loc_ident(declared)
        } else {
            Self::escape_ident(declared.to_string())
        }
    }

    /// Parameter name for a captured cell. The body emits `rust_ident`
    /// (the first declaration's spelling). A loc-split outer cell keeps
    /// that bare spelling; the shadow is `shadow_param_name`.
    pub fn capture_param_name(&self, name: &str) -> String {
        if self.uses_loc_ident(name) {
            Self::escape_ident(
                self.outer_bindings
                    .get(name)
                    .map(|o| o.data.name.clone())
                    .unwrap_or_else(|| name.to_string()),
            )
        } else {
            self.rust_ident(name)
        }
    }

    /// `__loc_` parameter. The body spells this from the declaration,
    /// not from the use site that landed in `requested_variables`.
    pub fn shadow_param_name(&self, name: &str) -> String {
        let declared = self
            .variables
            .get(name)
            .map(|v| v.data.name.clone())
            .unwrap_or_else(|| name.to_string());
        Self::loc_ident(&declared)
    }

    /// Callee closed over `wanted`. A same rust type means the outer cell
    /// (RK's step `H` must not replace global curvature `H`). A callee
    /// nested under the shadow lists the name in `inner_shadows` and is
    /// excluded by [`Self::pass_outer_cell`].
    pub fn capture_uses_outer(&self, name: &str, wanted: &RosyType) -> bool {
        if !self.uses_loc_ident(name) {
            return false;
        }
        let Some(outer) = self.outer_bindings.get(name) else {
            return false;
        };
        outer.data.r#type.as_rust_type() == wanted.as_rust_type()
    }

    /// Visible binding is a same-type shadow of an outer cell. A nested
    /// procedure that mentions the name closed over this cell.
    pub fn closes_over_visible_shadow(&self, name: &str) -> bool {
        if self.uses_loc_ident(name) {
            return false;
        }
        let Some(cur) = self.variables.get(name) else {
            return false;
        };
        cur.scope == VariableScope::Higher && self.outer_bindings.contains_key(name)
    }

    /// Pass the outer cell rather than the `__loc_` shadow.
    pub fn pass_outer_cell(
        &self,
        name: &str,
        wanted: &RosyType,
        inner_shadows: &BTreeSet<String>,
    ) -> bool {
        if inner_shadows.contains(name) {
            return false;
        }
        self.capture_uses_outer(name, wanted) || (self.split_rk_h && name == "H")
    }
}

/// Whether an expression produces an owned value or a reference.
///
/// This drives how consumers wrap the expression:
/// - Owned + needs ref → `&expr`
/// - Ref + needs owned (Copy) → `expr` (auto-deref)
/// - Ref + needs owned (non-Copy) → `expr.clone()`
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum ValueKind {
    /// A fresh value: literals, operator results, function returns.
    /// Can be moved into assignment without cloning.
    #[default]
    Owned,
    /// A reference to an existing variable (`&X` or `X` where X: &T).
    /// Must be cloned to own for non-Copy types.
    Ref,
}

#[derive(Default)]
pub struct TranspilationOutput {
    pub serialization: String,
    pub requested_variables: BTreeSet<String>,
    pub value_kind: ValueKind,
    /// Set when this is an array element (`Z(2)`): see [`ElementArg`].
    pub element: Option<ElementArg>,
}

/// An array element in a statement's argument list.
///
/// COSY passes an array element to any procedure as a copy: `STCRE '5' Z(2)`,
/// `VELGET V 3 Z(I)`, `DAPEE X 1 Z(2)` all leave the element as it was
/// (rosy-team/rosy#123 finding 61). So when an intrinsic procedure writes
/// into an element, [`TranspilationOutput::as_mut_ref`] and
/// [`TranspilationOutput::as_place`] hand it a temporary holding the
/// element's value, which is dropped afterwards; with `ROSY_STRICT=1` the
/// program stops there, naming the procedure and the element.
#[derive(Debug, Clone)]
pub struct ElementArg {
    /// The statement's keyword ([`TranspilationInputContext::statement`]).
    pub statement: String,
    /// The element as written in the source, e.g. `Z(I+1)`.
    pub source: String,
}

impl ElementArg {
    /// `read` (the element's value) wrapped as the temporary copy.
    fn copy_of(&self, read: &str) -> String {
        format!(
            "rosy_lib::strict::element_copy({read}, {:?}, {:?})",
            self.statement, self.source
        )
    }
}

impl TranspilationOutput {
    /// Get this expression as an owned value for assignment or value context.
    /// - Owned → expr (move/copy)
    /// - Ref(&X) + Copy → X (strip & to get bare name)
    /// - Ref(X) + Copy → (*X) (deref &mut T)
    /// - Ref(&X) + non-Copy → X.clone()
    /// - Ref(X) + non-Copy → (*X).clone()
    pub fn as_owned(&self, ty: &RosyType) -> String {
        match self.value_kind {
            ValueKind::Owned => self.serialization.clone(),
            ValueKind::Ref => {
                if let Some(inner) = self.serialization.strip_prefix('&') {
                    if ty.is_copy() {
                        inner.to_string()
                    } else {
                        format!("{inner}.clone()")
                    }
                } else if ty.is_copy() {
                    format!("(*{})", self.serialization)
                } else {
                    format!("(*{}).clone()", self.serialization)
                }
            }
        }
    }

    /// Get this expression as a shared reference for trait method arguments.
    /// - Owned → &expr
    /// - Ref(&X) → &X (already a shared reference)
    /// - Ref(X) → &*X (deref &mut T to get &T)
    pub fn as_ref(&self) -> String {
        match self.value_kind {
            // An array read that is only borrowed does not need its own copy.
            ValueKind::Owned if is_single_call(&self.serialization, "rosy_get(") => {
                format!(
                    "&*rosy_get_ref({}",
                    &self.serialization["rosy_get(".len()..]
                )
            }
            ValueKind::Owned => format!("&{}", self.serialization),
            ValueKind::Ref => {
                if self.serialization.starts_with('&') {
                    self.serialization.clone()
                } else {
                    format!("&*{}", self.serialization)
                }
            }
        }
    }

    /// Get this expression as a mutable reference for function/procedure arguments.
    /// - Owned → &mut expr
    /// - Ref(&X) → &mut X (strip & and add &mut)
    /// - Ref(X) → &mut *X (deref &mut T to get &mut T)
    /// - An array element → `&mut` a temporary copy of it ([`ElementArg`])
    pub fn as_mut_ref(&self) -> String {
        match self.value_kind {
            ValueKind::Owned => match &self.element {
                Some(element) => format!("&mut {}", element.copy_of(&self.serialization)),
                None => format!("&mut {}", self.serialization),
            },
            ValueKind::Ref => {
                if let Some(inner) = self.serialization.strip_prefix('&') {
                    format!("&mut {}", inner)
                } else {
                    format!("&mut *{}", self.serialization)
                }
            }
        }
    }

    /// [`Self::as_mut_ref`] for an argument the procedure fills as an array
    /// (POLVAL's and CPOLVAL's results): the copy of an element goes in as a
    /// one-entry array, `&mut vec![copy]`, and is dropped with it.
    pub fn as_mut_array_ref(&self) -> String {
        match (&self.element, self.value_kind) {
            (Some(element), ValueKind::Owned) => {
                format!("&mut vec![{}]", element.copy_of(&self.serialization))
            }
            _ => self.as_mut_ref(),
        }
    }

    /// Get this expression as a place a statement assigns to (`P = value;`).
    /// - Owned → expr (a local variable)
    /// - Ref(&X) → X
    /// - Ref(X) → *X (X is `&mut T`)
    /// - An array element → a temporary copy of it ([`ElementArg`]), so
    ///   the assignment leaves the element unchanged, as in COSY
    pub fn as_place(&self) -> String {
        match self.value_kind {
            ValueKind::Owned => match &self.element {
                Some(element) => format!("(*&mut {})", element.copy_of(&self.serialization)),
                None => self.serialization.clone(),
            },
            ValueKind::Ref => {
                if let Some(inner) = self.serialization.strip_prefix('&') {
                    inner.to_string()
                } else {
                    format!("*{}", self.serialization)
                }
            }
        }
    }

    /// Get this expression as a plain value (for arithmetic, conditions, casts).
    /// Refs clone so `ANY` / `RosyValue` args do not move out of `&mut`.
    /// - Owned → expr
    /// - Ref(&X) → X.clone()
    /// - Ref(X) → (*X).clone()
    pub fn as_value(&self) -> String {
        match self.value_kind {
            ValueKind::Owned => self.serialization.clone(),
            ValueKind::Ref => {
                if let Some(inner) = self.serialization.strip_prefix('&') {
                    format!("{inner}.clone()")
                } else {
                    format!("(*{}).clone()", self.serialization)
                }
            }
        }
    }

    /// Numeric context: `f64`, unwrapping `RosyValue` when `ty` is ANY.
    pub fn as_re(&self, ty: &RosyType) -> String {
        if ty.is_any() {
            format!("rosy_as_f64(&({}))", self.as_value())
        } else {
            self.as_value()
        }
    }
}

/// `expr` is exactly one call `name...(...)`, with nothing after its `)`.
fn is_single_call(expr: &str, name: &str) -> bool {
    if !expr.starts_with(name) {
        return false;
    }
    let mut depth = 0i32;
    let mut in_str = false;
    let mut prev = '\0';
    for (i, c) in expr.char_indices().skip(name.len() - 1) {
        if in_str {
            if c == '"' && prev != '\\' {
                in_str = false;
            }
        } else if c == '"' {
            in_str = true;
        } else if c == '(' {
            depth += 1;
        } else if c == ')' {
            depth -= 1;
            if depth == 0 {
                return i == expr.len() - 1;
            }
        }
        prev = c;
    }
    false
}

pub fn types_compatible(provided: &RosyType, expected: &RosyType) -> bool {
    provided == expected || provided.is_any() || expected.is_any()
}

/// `&RosyValue` for dyn dispatch, wrapping a concrete value when needed.
pub fn emit_as_rosy_value_ref(out: &TranspilationOutput, ty: &RosyType) -> String {
    if ty.is_any() {
        out.as_ref()
    } else {
        format!("&RosyValue::from({})", out.as_ref())
    }
}

/// Unwrap a `RosyValue` expression to a concrete rust type.
pub fn emit_pass_as(
    name: &str,
    provided: &RosyType,
    expected: &RosyType,
    scope: VariableScope,
) -> (Vec<String>, String, Vec<String>) {
    let mut prelude = Vec::new();
    let mut writeback = Vec::new();
    let pass = match scope {
        VariableScope::Local => format!("&mut {name}"),
        VariableScope::Arg | VariableScope::Higher => name.to_string(),
    };
    if provided.as_rust_type() == expected.as_rust_type() {
        return (prelude, pass, writeback);
    }
    if expected.is_any() && expected.dimensions == 0 {
        let tmp = format!("__rosy_cap_{name}");
        prelude.push(format!(
            "let mut {tmp} = RosyValue::from(({name}).clone());"
        ));
        let lhs = match scope {
            VariableScope::Local => name.to_string(),
            VariableScope::Arg | VariableScope::Higher => format!("*{name}"),
        };
        writeback.push(format!(
            "{lhs} = {};",
            emit_unwrap_rosy_value(tmp.clone(), provided)
        ));
        return (prelude, format!("&mut {tmp}"), writeback);
    }
    if provided.is_any() {
        let tmp = format!("__rosy_cap_{name}");
        let src = if provided.dimensions > 0 {
            format!("RosyValue::from(({name}).clone())")
        } else {
            format!("({name}).clone()")
        };
        prelude.push(format!(
            "let mut {tmp} = {};",
            emit_unwrap_rosy_value(src, expected)
        ));
        return (prelude, format!("&mut {tmp}"), writeback);
    }
    let exp_rt = expected.as_rust_type();
    let got_rt = provided.as_rust_type();
    if exp_rt == "Vec<f64>" && got_rt == "f64" {
        let tmp = format!("__rosy_cap_{name}");
        prelude.push(format!("let mut {tmp} = vec![({name}).clone()];"));
        return (prelude, format!("&mut {tmp}"), writeback);
    }
    if exp_rt == "Vec<Vec<f64>>" && got_rt == "f64" {
        let tmp = format!("__rosy_cap_{name}");
        prelude.push(format!("let mut {tmp} = vec![vec![({name}).clone()]];"));
        return (prelude, format!("&mut {tmp}"), writeback);
    }
    if exp_rt == "Vec<Vec<f64>>" && got_rt == "Vec<f64>" {
        let tmp = format!("__rosy_cap_{name}");
        prelude.push(format!("let mut {tmp} = vec![({name}).clone()];"));
        return (prelude, format!("&mut {tmp}"), writeback);
    }
    if exp_rt == "f64" && got_rt == "Vec<f64>" {
        let tmp = format!("__rosy_cap_{name}");
        prelude.push(format!(
            "let mut {tmp} = ({name}).first().copied().unwrap_or(0.0);"
        ));
        return (prelude, format!("&mut {tmp}"), writeback);
    }
    if expected.is_any() && expected.dimensions > 0 && provided.dimensions == 0 {
        let tmp = format!("__rosy_cap_{name}");
        let mut cell = format!("RosyValue::from(({name}).clone())");
        for _ in 0..expected.dimensions {
            cell = format!("vec![{cell}]");
        }
        prelude.push(format!("let mut {tmp} = {cell};"));
        return (prelude, format!("&mut {tmp}"), writeback);
    }
    (prelude, pass, writeback)
}

pub fn needs_box_as_any(provided: &RosyType, expected: &RosyType) -> bool {
    expected.is_any() && expected.dimensions == 0 && (provided.dimensions > 0 || !provided.is_any())
}

pub fn emit_unwrap_rosy_value(expr: String, ty: &RosyType) -> String {
    if ty.is_any() && ty.dimensions == 3 {
        return format!("({expr}).expect_arr3()?");
    }
    if ty.is_any() && ty.dimensions >= 2 {
        return format!("({expr}).expect_arr2()?");
    }
    if ty.is_any() && ty.dimensions == 1 {
        return format!("({expr}).expect_arr()?");
    }
    if ty.dimensions >= 2 && ty.base_type == RosyBaseType::RE {
        return format!("({expr}).expect_re2()?");
    }
    if ty.dimensions > 0 && ty.base_type == RosyBaseType::RE {
        return format!("({expr}).expect_ve()?");
    }
    if ty.dimensions > 0 && ty.base_type == RosyBaseType::CD {
        return format!("({expr}).expect_arr()?.into_iter().map(|x| x.as_cd()).collect()");
    }
    if ty.dimensions > 0 && ty.base_type == RosyBaseType::DA {
        return format!(
            "({expr}).expect_arr()?.into_iter().map(|x| x.expect_da().unwrap_or_else(|_| DA::zero())).collect()"
        );
    }
    match ty.base_type {
        RosyBaseType::ANY => expr,
        RosyBaseType::RE => format!("({expr}).expect_re()?"),
        RosyBaseType::ST => format!("({expr}).expect_st()?"),
        RosyBaseType::LO => format!("({expr}).expect_lo()?"),
        RosyBaseType::CM => format!("({expr}).expect_cm()?"),
        RosyBaseType::VE => format!("({expr}).expect_ve()?"),
        RosyBaseType::DA => format!("({expr}).expect_da()?"),
        RosyBaseType::CD => format!("({expr}).expect_cd()?"),
    }
}

// helper for indenting blocks
pub fn indent(st: String) -> String {
    st.lines()
        .map(|line| format!("\t{}", line))
        .collect::<Vec<String>>()
        .join("\n")
}
// helper for adding context to a vec of  errors
pub fn add_context_to_all(arr: Vec<Error>, context: String) -> Vec<Error> {
    arr.into_iter()
        .map(|err| err.context(context.clone()))
        .collect()
}
