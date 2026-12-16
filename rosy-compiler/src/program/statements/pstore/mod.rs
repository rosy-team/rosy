//! # Distributed Particle Store Statements (MPI)
//!
//! The particle store keeps a beam's particles spread over the processes of
//! an MPI run. Each process owns the particles in one region of space (one
//! contiguous range of Morton keys), and the store builds the fast multipole
//! method's tree over all of them. These statements move particles between
//! the store and ordinary arrays, so a program's loops index them as usual.
//! See `docs/distributed-storage.md` for the design, and `rosy_lib`'s
//! `RosyMPIContext` for the functions each statement calls.
//!
//! ## Rules for every statement
//!
//! - Every argument is a variable. The statement reads some and writes
//!   others; each statement's page says which.
//! - Every process must make the same call, in the same order, except
//!   [`pscost`], which only touches the calling process.
//! - Positions in arrays and particle numbers count from 1.
//! - A program using them runs on any number of processes, one included.
//!
//! ## A typical step
//!
//! ```text
//! PSLOAD x y z px py pz f n e count;    { once: hand the particles over }
//! PSBUILD q wx wy wz relg;              { build the tree }
//! PSGET x y z px py pz f n e ids nown;  { this process's particles, then nearby copies }
//! PSLISTS ...;                          { which particles sit in and around each leaf }
//! { ... compute forces, move particles ... }
//! PSPUT x y z px py pz e;               { write the owned ones back }
//! ```
//!
//! ## Statements
//!
//! Loading and building:
//! - **[`psload`]** — `PSLOAD x y z px py pz f n e count;` — hand this process's particles to the store
//! - **[`psbuild`]** — `PSBUILD q wx wy wz relg;` — rebuild the tree in the beam's rest frame
//! - **[`psremove`]** — `PSREMOVE keep info k removed nremoved ncool;` — drop particles, renumbering the rest
//!
//! Reading and writing particles:
//! - **[`psget`]** — `PSGET x y z px py pz f n e ids nown;` — owned particles, then nearby copies
//! - **[`psput`]** — `PSPUT x y z px py pz e;` — write owned particles back
//! - **[`pshalo`]** — `PSHALO;` — refresh the nearby copies after `PSPUT`
//!
//! The tree:
//! - **[`pslists`]** — `PSLISTS snumbs start_snumbs nnumbs start_nnumbs cx cy cz nleaves;` — each leaf's particles and neighbours
//! - **[`psleafloc`]** — `PSLEAFLOC index;` — where each leaf's local expansion lives
//! - **[`psprev`]** — `PSPREV ids start;` — each particle's neighbours before the last build
//! - **[`pspos`]** — `PSPOS ids positions;` — where each particle number sits in the arrays
//! - **[`psbounds`]** — `PSBOUNDS xmin ymin zmin dzero;` — the cube of the last build
//! - **[`psscaled`]** — `PSSCALED sx sy sz;` — positions in that cube, scaled to 0..1
//! - **[`pssizes`]** — `PSSIZES nmult nloc depth;` — expansions held, and the tree's depth
//! - **[`pstreeall`]** — `PSTREEALL bx by bz count;` — every particle's tree coordinates, on the first process
//! - **[`pstreeset`]** — `PSTREESET bx by bz count;` — tree coordinates for the next build
//!
//! Fast multipole passes:
//! - **[`psup`]** — `PSUP level list count;` — upward-pass work list for one level
//! - **[`psdown`]** — `PSDOWN level list count;` — downward-pass work list for one level
//! - **[`psmsync`]** — `PSMSYNC cells level;` — exchange one level's multipole expansions
//! - **[`pslsync`]** — `PSLSYNC cells level;` — exchange one level's local expansions
//! - **[`pscost`]** — `PSCOST leaf seconds;` — charge measured work to a leaf, for balancing
//! - **[`psfmmprocs`]** — `PSFMMPROCS nprocs balance procs;` — the process fmmcpp would give each leaf
//!
//! Sums and output:
//! - **[`pssum`]** — `PSSUM values count total;` — sum over all processes, correctly rounded
//! - **[`pssumseq`]** — `PSSUMSEQ values count total;` — sum in particle order, as a one-process loop adds
//! - **[`psmax`]** — `PSMAX values count max;` — largest value over all processes
//! - **[`psall`]** — `PSALL x y z px py pz f n e count;` — every particle, in number order, on the first process
//! - **[`psslice`]** — `PSSLICE x y z px py pz f n e first count;` — this process's share, in number order
//! - **[`pswrite`]** — `PSWRITE unit lines count;` — every process's lines, written to one file

use anyhow::{Error, Result};
use std::collections::BTreeSet;

use crate::{
    program::{
        expressions::core::variable_identifier::VariableIdentifier,
        statements::core::variable_args::{ArgUse, mutable_places},
    },
    transpile::*,
};

pub(crate) use crate::program::statements::core::variable_args::variables;

pub mod psall;
pub mod psbounds;
pub mod psbuild;
pub mod pscost;
pub mod psdown;
pub mod psfmmprocs;
pub mod psget;
pub mod pshalo;
pub mod psleafloc;
pub mod pslists;
pub mod psload;
pub mod pslsync;
pub mod psmax;
pub mod psmsync;
pub mod pspos;
pub mod psprev;
pub mod psput;
pub mod psremove;
pub mod psscaled;
pub mod psslice;
pub mod pssizes;
pub mod pssum;
pub mod pssumseq;
pub mod pstreeall;
pub mod pstreeset;
pub mod psup;
pub mod pswrite;

/// Every statement's name. An unknown procedure name close to one of these
/// is an error rather than a do-nothing call
/// ([`crate::program::statements::core::procedure_call`]).
pub const NAMES: &[&str] = &[
    "PSALL", "PSBOUNDS", "PSBUILD", "PSCOST", "PSDOWN", "PSFMMPROCS", "PSGET", "PSHALO",
    "PSLEAFLOC", "PSLISTS", "PSLOAD", "PSLSYNC", "PSMAX", "PSMSYNC", "PSPOS", "PSPREV", "PSPUT",
    "PSREMOVE", "PSSCALED", "PSSLICE", "PSSIZES", "PSSUM", "PSSUMSEQ", "PSTREEALL", "PSTREESET",
    "PSUP", "PSWRITE",
];

/// Why an unknown procedure name must not be compiled as a do-nothing call
/// (COSY syntax turns unknown procedures into no-ops so that missing COSY
/// graphics routines don't stop a program): it is the old name of EXTERN,
/// it uses the store's `PS` prefix, or it is a near miss of a store
/// statement, EXTERN or COULSUM. Dropping such a call silently would skip
/// real work (a misspelled PSREMOVE would never remove a particle).
pub fn unknown_statement_error(name: &str) -> Option<String> {
    let upper = name.to_ascii_uppercase();
    if upper == "KERNEL" {
        return Some("KERNEL was renamed to EXTERN: write EXTERN 'file' 'function' ...".to_string());
    }
    let names = NAMES.iter().copied().chain(["EXTERN", "COULSUM"]);
    let closest = names
        .map(|n| (edit_distance(&upper, n), n))
        .min()
        .filter(|(d, _)| *d <= 2 && upper.len() >= 4);
    if upper.starts_with("PS") && upper.len() > 2 || closest.is_some() {
        let hint = closest.map(|(_, n)| format!(" (did you mean {n}?)")).unwrap_or_default();
        return Some(format!(
            "'{name}' is not a Rosy statement{hint}; unknown names this close to the store's statements are errors, not do-nothing calls"
        ));
    }
    None
}

/// Levenshtein distance between two ASCII words.
fn edit_distance(a: &str, b: &str) -> usize {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, &ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, &cb) in b.iter().enumerate() {
            cur[j + 1] = (prev[j] + usize::from(ca != cb)).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        prev = cur;
    }
    prev[b.len()]
}

#[cfg(test)]
mod unknown_name_tests {
    use super::unknown_statement_error;

    #[test]
    fn near_misses_of_store_statements_are_errors() {
        assert!(unknown_statement_error("KERNEL").unwrap().contains("renamed to EXTERN"));
        assert!(unknown_statement_error("PSREMOV").unwrap().contains("did you mean PSREMOVE?"));
        assert!(unknown_statement_error("psremove_all").is_some(), "store prefix");
        assert!(unknown_statement_error("EXTRN").unwrap().contains("did you mean EXTERN?"));
        assert!(unknown_statement_error("COLSUM").unwrap().contains("did you mean COULSUM?"));
        // COSY routines Rosy leaves out on purpose stay do-nothing calls.
        for name in ["GRMOVE", "GRDRAW", "GRCHAR", "CLEAR", "GRWDTH", "GRPROJ", "MQ"] {
            assert_eq!(unknown_statement_error(name), None, "{name}");
        }
    }
}

/// `rosy_mpi_context.<method>(args)`: the call to the statement's function
/// in `rosy_lib`. An argument the statement only reads goes over as `&x`,
/// any other as `&mut x`.
pub(crate) fn transpile_call(
    statement: &str,
    method: &str,
    args: &[(&VariableIdentifier, ArgUse)],
    context: &mut TranspilationInputContext,
) -> Result<TranspilationOutput, Vec<Error>> {
    let mut requested_variables = BTreeSet::from([MPI_CONTEXT_KEY.to_string()]);
    let places = mutable_places(statement, args.iter().map(|(arg, _)| *arg), context, &mut requested_variables)?;
    let places: Vec<String> = places
        .into_iter()
        .zip(args)
        .map(|(place, (_, used))| match used {
            ArgUse::Reads => place.replacen("&mut ", "&", 1),
            _ => place,
        })
        .collect();
    // The comment is what makes the program build with MPI: `rosy-cli` and
    // `compiler::api` look for `.ps_call(` in the generated code (how these
    // statements were called up to 1.19), and `rosy-cli` 1.19 and older,
    // which a `cargo install` can pair with this compiler, know nothing else.
    let serialization = format!(
        "rosy_mpi_context.{method}({}).context(\"...in {statement}\")?; /* .ps_call( */",
        places.join(", "),
    );
    Ok(TranspilationOutput {
        serialization,
        requested_variables,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::pssum::PssumStatement;
    use crate::ast::{CosyParser, FromRule, Rule};
    use pest::Parser;

    fn build(source: &str) -> anyhow::Result<Option<PssumStatement>> {
        let pair = CosyParser::parse(Rule::pssum, source).expect("PSSUM should parse").next().unwrap();
        PssumStatement::from_rule(pair)
    }

    /// A wrong argument count names the arguments; a string is refused.
    #[test]
    fn wrong_arguments_say_what_is_expected() {
        assert!(build("PSSUM v n total;").unwrap().is_some());
        let few = build("PSSUM v n;").unwrap_err().to_string();
        assert_eq!(few, "PSSUM takes 3 variables (values count total), found 2");
        let string = build("PSSUM 'v' n total;").unwrap_err().to_string();
        assert_eq!(string, "PSSUM takes variables only, not strings");
    }
}
