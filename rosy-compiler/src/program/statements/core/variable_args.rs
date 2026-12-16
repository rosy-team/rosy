//! # Statements whose arguments are variables it reads and writes
//!
//! Shared by the particle store's statements ([`crate::program::statements::pstore`]), `EXTERN`
//! ([`super::extern`]) and `COULSUM` ([`crate::program::statements::math::coulsum`]):
//! each argument is a variable, handed over as a mutable place, and a
//! variable that only such a statement writes takes its type from it.

use anyhow::{Context, Error, Result, anyhow, bail, ensure};
use std::collections::BTreeSet;

use crate::{
    ast::*,
    program::{
        expressions::core::variable_identifier::VariableIdentifier, statements::SourceLocation,
    },
    resolve::{ExprRecipe, ResolutionRule, ScopeContext, TypeResolver},
    transpile::*,
};
use rosy_lib::RosyType;

/// Each argument as a `&mut` place in the generated code, in order. The
/// variables a place needs from an enclosing scope go into `requested`.
pub fn mutable_places<'a>(
    statement: &str,
    args: impl IntoIterator<Item = &'a VariableIdentifier>,
    context: &mut TranspilationInputContext,
    requested: &mut BTreeSet<String>,
) -> Result<Vec<String>, Vec<Error>> {
    let mut places = Vec::new();
    for arg in args {
        let output = arg.transpile(context).map_err(|e| {
            add_context_to_all(e, format!("...while transpiling an argument of {statement}"))
        })?;
        requested.extend(output.requested_variables.clone());
        let scope = &context
            .variables
            .get(&arg.name)
            .ok_or_else(|| vec![anyhow!("Variable '{}' is not defined in this scope!", arg.name)])?
            .scope;
        places.push(match scope {
            VariableScope::Local => format!("&mut {}", output.serialization),
            VariableScope::Arg => format!("&mut *{}", output.serialization),
            VariableScope::Higher => {
                requested.insert(arg.name.clone());
                format!("&mut *{}", output.serialization)
            }
        });
    }
    Ok(places)
}

/// What a statement does with one of its arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgUse {
    /// Only read.
    Reads,
    /// Written with a list of reals. A variable nothing else types becomes a
    /// list (`VE`), or an array of reals if it was declared with a length
    /// (`VARIABLE X 1 n`).
    WritesList,
    /// Written with one real. A variable nothing else types becomes `RE`.
    WritesReal,
    /// Read, then written with one real (`PSREMOVE`'s `ncool`).
    UpdatesReal,
    /// An array of untyped cells, read and written in place.
    Cells,
}

/// Types the variables a statement writes: an argument written with a list
/// or a real, that nothing else types, takes that type (see [`ArgUse`]).
pub fn infer_written(
    statement: &str,
    args: &[(&VariableIdentifier, ArgUse)],
    resolver: &mut TypeResolver,
    ctx: &mut ScopeContext,
    source_location: SourceLocation,
) -> Result<()> {
    for &(arg, used) in args {
        if !matches!(used, ArgUse::WritesList | ArgUse::WritesReal | ArgUse::UpdatesReal) {
            continue;
        }
        let Some(slot) = ctx.variables.get(&arg.name).cloned() else {
            continue;
        };
        let Some(node) = resolver.nodes.get_mut(&slot) else {
            continue;
        };
        if matches!(node.rule, ResolutionRule::Unresolved) {
            let ty = if used != ArgUse::WritesList {
                RosyType::RE()
            } else if node.extra_dims > 0 {
                RosyType::new(rosy_lib::RosyBaseType::RE, node.extra_dims)
            } else {
                RosyType::VE()
            };
            node.rule = ResolutionRule::InferredFrom {
                recipe: ExprRecipe::Literal(ty),
                reason: format!("{statement} writes it"),
            };
            node.assigned_at = Some(source_location.clone());
        }
    }
    Ok(())
}

/// The variables of one statement, in order. `names` are the arguments'
/// names, for the error when the count is wrong.
pub fn variables<const N: usize>(
    pair: pest::iterators::Pair<Rule>,
    rule: Rule,
    statement: &str,
    names: [&str; N],
) -> Result<[VariableIdentifier; N]> {
    ensure!(
        pair.as_rule() == rule,
        "Expected `{rule:?}` rule when building {statement}, found: {:?}",
        pair.as_rule()
    );
    let mut args = Vec::with_capacity(N);
    for inner in pair.into_inner() {
        match inner.as_rule() {
            Rule::string => bail!("{statement} takes variables only, not strings"),
            Rule::variable_identifier => args.push(
                VariableIdentifier::from_rule(inner)
                    .with_context(|| format!("Failed to build an argument of {statement}"))?
                    .ok_or_else(|| anyhow!("Expected a variable in {statement}"))?,
            ),
            _ => {}
        }
    }
    let found = args.len();
    args.try_into().map_err(|_| {
        if N == 0 {
            anyhow!("{statement} takes no arguments, found {found}")
        } else {
            anyhow!("{statement} takes {N} variables ({}), found {found}", names.join(" "))
        }
    })
}

