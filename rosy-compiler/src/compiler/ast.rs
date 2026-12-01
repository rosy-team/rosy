//! # Parser & AST Infrastructure
//!
//! PEG grammar integration via [pest](https://pest.rs) and the Pratt parser
//! for expression precedence.
//!
//! ## Grammar
//!
//! The PEG grammar lives at `rosy-compiler/assets/rosy.pest` and defines all Rosy
//! language constructs. The generated [`CosyParser`] provides parsing entry
//! points.
//!
//! ## Operator Precedence
//!
//! The [`PRATT_PARSER`] defines expression operator precedence (lowest → highest):
//!
//! | Priority | Operators |
//! |----------|-----------|
//! | 0 | `OR` |
//! | 1 | `AND` |
//! | 2 | `&` `=` `#` `<` `>` `<=` `>=` |
//! | 3 | `+` `-` |
//! | 4 | `*` `/` |
//! | 4 | unary `-` (COSY syntax: the tokens `-1 *`; Rosy syntax: prefix, below `^`) |
//! | 5 | `^` (left-assoc, like COSY) |
//! | 6 | `\|` `%` |
//!
//! ## FromRule Trait
//!
//! All AST nodes implement [`FromRule`] to construct themselves from a pest
//! parse pair.

use crate::program::expressions::Expr;
use crate::program::syntax_config;
use anyhow::{Context, Result, ensure};
use pest::Parser as _;
use pest::iterators::Pairs;
use pest::pratt_parser::PrattParser;
use pest_derive::Parser;
use rosy_lib::{RosyBaseType, RosyType};

#[derive(Parser)]
#[grammar = "../assets/rosy.pest"]
pub struct CosyParser;

/// Rosy sources must be `BEGIN…END`. COSY mains and INCLUDE bodies are fragments.
/// COSY syntax parses through `fox_fragment`, which yields the same
/// `fragment` pair but turns off the Rosy-only AND/OR operators.
pub fn parse_source(source: &str) -> Result<Pairs<'_, Rule>, pest::error::Error<Rule>> {
    let rule = if syntax_config::is_cosy_syntax() {
        Rule::fox_fragment
    } else {
        Rule::program
    };
    CosyParser::parse(rule, source)
}

pub fn parse_include(source: &str) -> Result<Pairs<'_, Rule>, pest::error::Error<Rule>> {
    let rule = if syntax_config::is_cosy_syntax() {
        Rule::fox_fragment
    } else {
        Rule::plain_fragment
    };
    CosyParser::parse(rule, source)
}

/// Parse a lone expression in the current file's syntax (yields an `expr`).
pub fn parse_expr(source: &str) -> Result<Pairs<'_, Rule>, pest::error::Error<Rule>> {
    let rule = if syntax_config::is_cosy_syntax() {
        Rule::fox_expr
    } else {
        Rule::expr
    };
    CosyParser::parse(rule, source)
}

/// Operator table. Unary minus is `neg_op` (see `neg_expr` in rosy.pest).
/// COSY syntax: COSY reads `-` as the tokens `-1 *`, so `neg_op` is an
/// infix `*` after the `neg_sign` primary (-1): `X/-Y` = `X/-1*Y` = -6 and
/// `2^-2` = `2^-1*2` = 1 for X=3, Y=2 (Intel COSY 10.2).
/// Rosy syntax: `neg_op` is a prefix operator between `*` and `^`, the
/// usual rule (`X/-Y` = -1.5, `2^-2` = 0.25). In both, `-X^2` = -(X^2)
/// and `^` groups left to right as in COSY (`2^3^2` = 64).
fn build_pratt_parser(cosy_syntax: bool) -> PrattParser<Rule> {
    use Rule::*;
    use pest::pratt_parser::{Assoc::*, Op};

    let parser = PrattParser::new()
        // Lowest precedence (Priority 0): logical OR
        .op(Op::infix(or_op, Left))
        // Priority 1: logical AND (binds tighter than OR)
        .op(Op::infix(and_op, Left))
        // Priority 2: concatenation, equality, not-equals, comparisons
        .op(Op::infix(concat, Left)
            | Op::infix(eq, Left)
            | Op::infix(neq, Left)
            | Op::infix(lt, Left)
            | Op::infix(gt, Left)
            | Op::infix(lte, Left)
            | Op::infix(gte, Left))
        // Priority 3: Addition and Subtraction
        .op(Op::infix(add, Left) | Op::infix(sub, Left));
    // Priority 4: Multiplication and Division (and COSY's unary `-1 *`)
    let parser = if cosy_syntax {
        parser.op(Op::infix(mult, Left) | Op::infix(div, Left) | Op::infix(neg_op, Left))
    } else {
        parser
            .op(Op::infix(mult, Left) | Op::infix(div, Left))
            .op(Op::prefix(neg_op))
    };
    parser
        // Priority 5: Exponentiation, left to right like COSY: 2^3^2 = 64
        .op(Op::infix(pow, Left))
        // Priority 6: Extraction (|) and Derivation (%)
        .op(Op::infix(extract, Left) | Op::infix(derive, Left))
}

/// Pratt parser for Rosy syntax (`.rosy`).
pub static PRATT_PARSER: std::sync::LazyLock<PrattParser<Rule>> =
    std::sync::LazyLock::new(|| build_pratt_parser(false));

/// Pratt parser for COSY syntax (`.fox`).
pub static PRATT_PARSER_COSY: std::sync::LazyLock<PrattParser<Rule>> =
    std::sync::LazyLock::new(|| build_pratt_parser(true));

/// The operator table for the current file's syntax.
pub fn pratt_parser() -> &'static PrattParser<Rule> {
    if syntax_config::is_cosy_syntax() {
        &PRATT_PARSER_COSY
    } else {
        &PRATT_PARSER
    }
}

pub trait FromRule: Sized {
    fn from_rule(pair: pest::iterators::Pair<Rule>) -> Result<Option<Self>>;
}
// helper to build RosyType from type rule
pub fn build_type(pair: pest::iterators::Pair<Rule>) -> Result<(RosyType, Vec<Expr>)> {
    ensure!(
        pair.as_rule() == Rule::r#type,
        "Expected `type` rule when building type, found: {:?}",
        pair.as_rule()
    );

    let mut inner_pair = pair.into_inner();
    let type_str = inner_pair
        .next()
        .context("Missing type string when building var decl!")?
        .as_str()
        .to_string();
    let mut dimensions: Vec<Expr> = Vec::new();
    for dim_pair in inner_pair {
        let expr = Expr::from_rule(dim_pair)
            .context("Failed to build dimension expression in variable declaration!")?
            .ok_or_else(|| anyhow::anyhow!("Expected expression in variable declaration"))?;
        dimensions.push(expr);
    }

    let base_type: RosyBaseType = type_str
        .as_str()
        .try_into()
        .with_context(|| format!("Unknown type: {type_str}"))?;
    let r#type = RosyType::new(base_type, dimensions.len());

    Ok((r#type, dimensions))
}

#[cfg(test)]
mod intrinsic_name_sync {
    fn pest_intrinsic_names() -> Vec<String> {
        let pest = include_str!("../../assets/rosy.pest");
        let mut names = Vec::new();
        for line in pest.lines() {
            let trimmed = line.trim();
            if !trimmed.starts_with("intrinsic_name") {
                continue;
            }
            for part in trimmed.split('|') {
                if let Some(start) = part.find('"') {
                    let rest = &part[start + 1..];
                    if let Some(end) = rest.find('"') {
                        let kw = rest[..end].to_ascii_uppercase();
                        if kw.chars().all(|c| c.is_ascii_alphanumeric()) {
                            names.push(kw);
                        }
                    }
                }
            }
        }
        names.sort();
        names.dedup();
        names
    }

    #[test]
    fn pest_intrinsic_names_match_registry_plus_constructors() {
        let mut expected: Vec<String> = rosy_lib::INTRINSICS
            .iter()
            .map(|i| i.name.to_string())
            .collect();
        expected.extend(["DA".into(), "CD".into()]);
        expected.sort();
        expected.dedup();

        let pest = pest_intrinsic_names();
        assert_eq!(
            pest, expected,
            "build.rs should rewrite `intrinsic_name` from rosy_lib::INTRINSICS"
        );
    }
}

#[cfg(test)]
mod keyword_raw_order {
    use super::{CosyParser, Rule};
    use pest::Parser as _;

    fn keyword_words() -> Vec<String> {
        let pest = include_str!("../../assets/rosy.pest");
        let line = pest
            .lines()
            .find(|l| l.starts_with("keyword_raw"))
            .expect("keyword_raw rule");
        line.split('|')
            .filter_map(|part| {
                let start = part.find('"')? + 1;
                let end = part[start..].find('"')? + start;
                Some(part[start..end].to_ascii_uppercase())
            })
            .collect()
    }

    /// An earlier word that is a prefix of a later one hides the later one
    /// (rosy-team/rosy#123 finding 23: WRITE hid WRITEM, READ hid READM).
    #[test]
    fn no_keyword_is_a_prefix_of_a_later_one() {
        let words = keyword_words();
        assert!(words.len() > 100, "parsed {} keywords", words.len());
        for (i, a) in words.iter().enumerate() {
            for b in &words[i + 1..] {
                assert!(
                    !b.starts_with(a.as_str()),
                    "keyword_raw lists {a} before {b}, so {b} is never a keyword"
                );
            }
        }
    }

    fn whole_keyword(word: &str) -> bool {
        CosyParser::parse(Rule::keyword, word).is_ok_and(|p| p.as_str() == word)
    }

    #[test]
    fn longer_keywords_are_keywords() {
        for w in ["WRITEM", "READM", "TANH", "WRITE", "READ", "TAN", "writem"] {
            assert!(whole_keyword(w), "{w} should be a keyword");
        }
        for w in ["WRITEMX", "WRITE_PART", "READMORE", "TANHX"] {
            assert!(!whole_keyword(w), "{w} should not be a keyword");
        }
    }

    #[test]
    fn writem_and_readm_parse_as_their_statements() {
        let src = "WRITEM X VI 20 DP IN DPAR; READM Y VI 20 DP IN DPAR;";
        let frag = CosyParser::parse(Rule::plain_fragment, src)
            .expect("parses")
            .next()
            .expect("fragment");
        let rules: Vec<Rule> = frag.into_inner().map(|p| p.as_rule()).collect();
        assert_eq!(rules, vec![Rule::writem, Rule::readm, Rule::EOI]);
    }
}
