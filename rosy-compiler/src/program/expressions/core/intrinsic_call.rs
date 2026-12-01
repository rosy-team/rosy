//! # Intrinsic call
//!
//! Generic AST node for a named intrinsic (`SIN(x)`, `POSITION(a, b)`, …).
//! Type rules and emit names come from [`rosy_lib::lookup_intrinsic`].

use crate::program::expressions::Expr;
use crate::resolve::{ExprRecipe, ScopeContext, TypeResolver, TypeSlot};
use crate::transpile::{
    TranspilationInputContext, TranspilationOutput, Transpile, TranspileableExpr, ValueKind,
};
use anyhow::{Context, Error, Result, bail};
use rosy_lib::RosyType;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;

/// The slots a `CONS`/`INT`/`NINT` argument reads, and the resolver's set of
/// cells that can hold a CM, CD or vector (filled after resolution).
pub type WideArg = RefCell<Option<(Vec<TypeSlot>, Rc<RefCell<crate::resolve::WideKinds>>)>>;

/// A registry-backed intrinsic call.
#[derive(Debug)]
pub struct IntrinsicCallExpr {
    pub name: String,
    pub args: Vec<Expr>,
    /// Set while the resolver builds this call's recipe (see
    /// [`Self::arg_holds_wide_kind`]).
    pub wide_arg: WideArg,
}

impl IntrinsicCallExpr {
    /// Remember which cells the argument of a `CONS`/`INT`/`NINT` reads.
    fn note_wide_arg(&self, resolver: &TypeResolver, inner: &ExprRecipe) {
        if crate::resolve::kind_preserving_intrinsic(&self.name) {
            *self.wide_arg.borrow_mut() = Some((
                crate::resolve::value_slots(inner),
                resolver.wide_kinds.clone(),
            ));
        }
    }

    /// The argument reads a cell that can hold a CM, CD or vector, so
    /// `CONS`/`INT`/`NINT` of it (when untyped) keeps that kind instead of
    /// giving a real (rosy-team/rosy#123, final typing round).
    fn arg_holds_wide_kind(&self) -> bool {
        self.wide_arg
            .borrow()
            .as_ref()
            .is_some_and(|(slots, wide)| wide.borrow().kept_by(&self.name, slots))
    }

    fn unary_result(&self, spec: &rosy_lib::Intrinsic, input: &RosyType) -> Option<RosyType> {
        if input.is_any()
            && crate::resolve::kind_preserving_intrinsic(&self.name)
            && self.arg_holds_wide_kind()
        {
            return Some(RosyType::ANY());
        }
        spec.unary_return_type(input)
    }
}

impl Transpile for IntrinsicCallExpr {
    fn transpile(
        &self,
        context: &mut TranspilationInputContext,
    ) -> Result<TranspilationOutput, Vec<Error>> {
        let spec = rosy_lib::lookup_intrinsic(&self.name)
            .ok_or_else(|| vec![anyhow::anyhow!("Unknown intrinsic `{}`", self.name)])?;

        if self.args.len() != spec.arity {
            return Err(vec![anyhow::anyhow!(
                "`{}` expects {} argument(s), got {}",
                self.name,
                spec.arity,
                self.args.len()
            )]);
        }

        let mut requested = BTreeSet::new();
        let mut arg_outs = Vec::with_capacity(self.args.len());
        let mut arg_types = Vec::with_capacity(self.args.len());
        for arg in &self.args {
            let ty = arg.type_of(context).map_err(|e| vec![e])?;
            let out = arg.transpile(context)?;
            requested.extend(out.requested_variables.iter().cloned());
            arg_types.push(ty);
            arg_outs.push(out);
        }

        let q = if spec.fallible { "?" } else { "" };
        let result_ty = match spec.arity {
            1 => self
                .unary_result(spec, &arg_types[0])
                .unwrap_or_else(RosyType::ANY),
            2 => spec
                .binary_return_type(&arg_types[0], &arg_types[1])
                .unwrap_or_else(RosyType::ANY),
            _ => RosyType::ANY(),
        };
        let mut serialization = match (spec.arity, spec.native_re, arg_types.first()) {
            (1, Some(native), Some(ty)) if *ty == RosyType::RE() => {
                format!("{}{}", arg_outs[0].as_value(), native)
            }
            (1, _, _) => format!("{}({}){q}", spec.rust_call, arg_outs[0].as_ref()),
            _ => {
                let refs: Vec<String> = arg_outs.iter().map(|o| o.as_ref()).collect();
                format!("{}({}){q}", spec.rust_call, refs.join(", "))
            }
        };
        if result_ty.is_any() {
            serialization = format!("RosyValue::from({serialization})");
        } else if !result_ty.is_any() && arg_types.iter().any(|t| t.is_any()) && spec.name != "ST" {
            serialization = crate::transpile::emit_unwrap_rosy_value(serialization, &result_ty);
        }

        Ok(TranspilationOutput {
            serialization,
            requested_variables: requested,
            value_kind: ValueKind::Owned,
            element: None,
        })
    }
}

impl TranspileableExpr for IntrinsicCallExpr {
    fn type_of(&self, context: &TranspilationInputContext) -> Result<RosyType> {
        let spec = rosy_lib::lookup_intrinsic(&self.name)
            .ok_or_else(|| anyhow::anyhow!("Unknown intrinsic `{}`", self.name))?;
        if self.args.len() != spec.arity {
            bail!(
                "`{}` expects {} argument(s), got {}",
                self.name,
                spec.arity,
                self.args.len()
            );
        }
        match spec.arity {
            1 => {
                let inner_type = self.args[0]
                    .type_of(context)
                    .with_context(|| format!("Failed to type operand of `{}`", self.name))?;
                self.unary_result(spec, &inner_type).ok_or_else(|| {
                    anyhow::anyhow!("`{}` not supported for type: {:?}", self.name, inner_type)
                })
            }
            2 => {
                let lhs = self.args[0].type_of(context)?;
                let rhs = self.args[1].type_of(context)?;
                spec.binary_return_type(&lhs, &rhs).ok_or_else(|| {
                    anyhow::anyhow!(
                        "`{}` not supported for types: {:?}, {:?}",
                        self.name,
                        lhs,
                        rhs
                    )
                })
            }
            n => bail!("Intrinsic `{}` has unsupported arity {n}", self.name),
        }
    }

    fn discover_expr_function_calls(
        &self,
        resolver: &mut TypeResolver,
        ctx: &ScopeContext,
    ) -> Option<Result<()>> {
        for arg in &self.args {
            if let Err(e) = resolver.discover_expr_function_calls(arg, ctx) {
                return Some(Err(e));
            }
        }
        // A CONS in a WRITE list has no recipe of its own.
        if self.args.len() == 1 {
            let inner = resolver.build_expr_recipe(&self.args[0], ctx, &mut HashSet::new());
            self.note_wide_arg(resolver, &inner);
        }
        Some(Ok(()))
    }

    fn build_expr_recipe(
        &self,
        resolver: &TypeResolver,
        ctx: &ScopeContext,
        deps: &mut HashSet<TypeSlot>,
    ) -> ExprRecipe {
        match self.args.len() {
            1 => {
                let inner = resolver.build_expr_recipe(&self.args[0], ctx, deps);
                self.note_wide_arg(resolver, &inner);
                ExprRecipe::UnaryIntrinsic {
                    name: self.name.clone(),
                    inner: Box::new(inner),
                }
            }
            2 if self.name == "POSITION" => ExprRecipe::Literal(RosyType::RE()),
            _ => ExprRecipe::Unknown(Some(format!(
                "cannot infer type of {} with {} args",
                self.name,
                self.args.len()
            ))),
        }
    }
}
