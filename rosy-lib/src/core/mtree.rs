//! # MTREE Runtime Helper
//!
//! `MTREE MB IB C L V LARR TL` (COSY 10.2, mpi_dafox.f SUBROUTINE MTREE and
//! MTREEF) lists the monomials needed to evaluate the IB DA vectors MB as a
//! tree, for fast evaluation: node 1 is the constant term, and every other
//! node is its parent node times one variable. Node I is at level L(I)
//! (its order; L(1) = 0) and multiplies by variable V(I) (V(1) = 0);
//! C(I + (J-1)*LARR) is the coefficient of node I's monomial in MB(J)
//! (0 for a monomial MB(J) lacks or above DANOT). TL is the number of
//! nodes, and L(TL+1) is set to 1. LARR is an input, the stride of C
//! between vectors (C(LARR, IB) as a 2-D array).
//!
//! The nodes are the terms of order <= DANOT of the vectors and their
//! ancestors, the parent of a monomial being it divided by its
//! highest-numbered variable (COSY's NFATH). They are listed depth first
//! from the constant, trying x1, x2, ... in turn at each level and
//! visiting a monomial once, the first time it is reached. Under DANOTW
//! the variables are tried by increasing weight, in the order COSY's
//! exchange sort leaves them, and a step costs the variable's weight.
//!
//! (Rosy used to emit one chain of nodes per term and to write the sixth
//! argument as an output: rosy-team/rosy#123 finding 37.)

use crate::taylor::{self, DA, MAX_VARS, Monomial};
use anyhow::{Result, bail};
use std::collections::{HashMap, HashSet};

/// The result of MTREE: C's entries as (0-based flat index, value), L,
/// V and TL.
pub struct MtreeOut {
    pub coeffs: Vec<(usize, f64)>,
    pub levels: Vec<f64>,
    pub vars: Vec<f64>,
    pub nterm: f64,
}

/// Build the MTREE tree of the first `ib` DA vectors of `da_array`, with
/// C's stride `larr` (see the module documentation).
pub fn rosy_mtree(
    da_array: &[DA],
    ib: impl crate::IntoF64,
    larr: impl crate::IntoF64,
) -> Result<MtreeOut> {
    let ib = ib.into_f64().round() as i64;
    let larr = larr.into_f64().round() as i64;
    let rt = taylor::get_runtime()?;
    let num_vars = rt.config.num_vars;
    let nocut = rt.config.max_order as u32;
    if ib < 0 || ib as usize > da_array.len() {
        bail!(
            "MTREE: {} DA vectors asked for, the first argument has {}",
            ib,
            da_array.len()
        );
    }
    let ib = ib as usize;

    // Weight (stored exponent step) of each variable: 1 unless DANOTW.
    let weight: Vec<u32> = (0..num_vars)
        .map(|v| {
            let idx = rt.variable_indices[v] as usize;
            (rt.monomial_list[idx].exponents[v] as u32).max(1)
        })
        .collect();
    // Variables by increasing weight, sorted as MTREEF sorts them (loop
    // 90: for each I, swap with every later J of smaller weight). This is
    // not a stable sort: weights (2,2,1) give x3, x2, x1.
    let mut order: Vec<usize> = (0..num_vars).collect();
    for i in 0..num_vars {
        for j in i + 1..num_vars {
            if weight[order[i]] > weight[order[j]] {
                order.swap(i, j);
            }
        }
    }

    let constant = Monomial::new([0u8; MAX_VARS]);
    let mut needed: HashSet<Monomial> = HashSet::new();
    needed.insert(constant);
    let mut coeff: HashMap<(Monomial, usize), f64> = HashMap::new();
    for (j, da) in da_array.iter().take(ib).enumerate() {
        for (m, c) in da.coeffs_iter() {
            if m.total_order as u32 > nocut {
                continue;
            }
            coeff.insert((m, j), c);
            // Mark the monomial and its ancestors (NFATH: remove one power
            // of the highest-numbered variable present).
            let mut cur = m;
            while needed.insert(cur) {
                let Some(v) = (0..num_vars).rev().find(|&v| cur.exponents[v] > 0) else {
                    break;
                };
                let mut e = cur.exponents;
                e[v] = e[v].saturating_sub(weight[v] as u8);
                cur = Monomial::new(e);
            }
        }
    }

    // Depth-first listing from the constant.
    let mut nodes: Vec<(Monomial, u32, usize)> = vec![(constant, 0, 0)];
    let mut visited: HashSet<Monomial> = HashSet::new();
    visited.insert(constant);
    let mut stack: Vec<(Monomial, u32, u32, usize)> = vec![(constant, 0, 0, 0)];
    // (monomial, level, order, next position in `order` to try)
    while let Some(top) = stack.last_mut() {
        let (m, level, ord, pos) = *top;
        if pos >= order.len() {
            stack.pop();
            continue;
        }
        let v = order[pos];
        if ord + weight[v] > nocut {
            stack.pop();
            continue;
        }
        top.3 += 1;
        let mut e = m.exponents;
        e[v] += weight[v] as u8;
        let child = Monomial::new(e);
        if needed.contains(&child) && visited.insert(child) {
            nodes.push((child, level + 1, v + 1));
            stack.push((child, level + 1, ord + weight[v], 0));
        }
    }

    let mut coeffs = Vec::with_capacity(nodes.len() * ib);
    for (i, (m, _, _)) in nodes.iter().enumerate() {
        for j in 0..ib {
            let flat = i as i64 + j as i64 * larr;
            if flat < 0 {
                bail!(
                    "MTREE: coefficient C({}) is before the array (LARR = {})",
                    flat + 1,
                    larr
                );
            }
            coeffs.push((flat as usize, coeff.get(&(*m, j)).copied().unwrap_or(0.0)));
        }
    }
    let mut levels: Vec<f64> = nodes.iter().map(|n| n.1 as f64).collect();
    levels.push(1.0);
    let vars: Vec<f64> = nodes.iter().map(|n| n.2 as f64).collect();
    Ok(MtreeOut {
        coeffs,
        levels,
        vars,
        nterm: nodes.len() as f64,
    })
}

/// Write `entries` (0-based index, value) into an array argument, growing
/// it if needed and leaving the other elements as they were (COSY writes
/// only those elements).
pub fn rosy_store_entries(dst: &mut impl crate::PolvalReDst, entries: &[(usize, f64)]) {
    let mut v = dst.load_re_vec();
    for &(i, x) in entries {
        if i >= v.len() {
            v.resize(i + 1, 0.0);
        }
        v[i] = x;
    }
    dst.store_re_vec(v);
}

/// `rosy_store_entries` for consecutive values from index 0.
pub fn rosy_store_prefix(dst: &mut impl crate::PolvalReDst, values: &[f64]) {
    let entries: Vec<(usize, f64)> = values.iter().copied().enumerate().collect();
    rosy_store_entries(dst, &entries);
}
