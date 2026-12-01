//! COSY's monomial numbering.
//!
//! COSY numbers the monomials of a DAINI setup in an order of its own,
//! which is what DACODE reports, what WRITEM stores (one monomial number
//! per term) and what binary files hold. Rosy keeps its own storage order
//! internally (graded over all variables, see `enumerate_monomials`) and
//! maps to COSY's numbers only at those boundaries.
//!
//! The order comes from DAINI in COSY's `dafox.f` (Intel COSY 10.2):
//! - the variables are split into a first half x1..x(IESP), IESP =
//!   (NV+1)/2, and a second half x(IESP+1)..x(NV) (codes IC1 and IC2,
//!   DADEC);
//! - the outer loop runs over the second half's monomials, by increasing
//!   order IO2 = 0..NO (none when NV = 1); the inner loop runs over the
//!   first half's monomials of order IO1 = 0..NO-IO2;
//! - within one half and one order, the exponents go in lexicographic
//!   order with the half's last variable most significant: its exponent
//!   increases slowest, then the one before it, and so on;
//! - with DANOTW weights, the exponent of a variable of weight w steps by
//!   w (COSY and Rosy both store x^k as exponent k*w) and orders count
//!   those stored exponents.
//!
//! Confirmed with DACODE in Intel COSY 10.2 for DAINI (1,1), (5,1), (1,2),
//! (6,2), (1,3), (4,3), (2,4), (1,6), (3,6), (2,7) and (4,3) with weights
//! (1,2,1), and by DAs COSY wrote with WRITEM and WRITEB.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use anyhow::{Result, bail};

use super::{Monomial, TaylorRuntime};

/// Exponent vectors of all monomials of (weighted) order `<= order` in
/// `weights.len()` variables, in COSY's numbering: monomial number k is
/// entry k-1.
pub fn cosy_monomials_weighted(order: u32, weights: &[u32]) -> Vec<Vec<u8>> {
    /// Exponent vectors over `w.len()` variables with sum exactly `d`,
    /// each exponent a multiple of its weight, last variable slowest.
    fn of_degree(w: &[u32], d: u32, out: &mut Vec<Vec<u8>>) {
        let Some((&wl, rest)) = w.split_last() else {
            if d == 0 {
                out.push(Vec::new());
            }
            return;
        };
        for last in (0..=d).step_by(wl.max(1) as usize) {
            let mut heads = Vec::new();
            of_degree(rest, d - last, &mut heads);
            for mut h in heads {
                h.push(last as u8);
                out.push(h);
            }
        }
    }
    /// All monomials of one half with order <= max, by increasing order.
    fn half(w: &[u32], max: u32) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        for d in 0..=max {
            of_degree(w, d, &mut out);
        }
        out
    }
    let (first, second) = weights.split_at(weights.len().div_ceil(2));
    let mut out = Vec::new();
    for outer in half(second, order) {
        let used: u32 = outer.iter().map(|&e| e as u32).sum();
        for mut inner in half(first, order - used) {
            inner.extend_from_slice(&outer);
            out.push(inner);
        }
    }
    out
}

/// [`cosy_monomials_weighted`] without weights.
pub fn cosy_monomials(order: u32, nvars: usize) -> Vec<Vec<u8>> {
    cosy_monomials_weighted(order, &vec![1; nvars])
}

/// The DANOTW weight of each variable of the current setup (all 1 without
/// DANOTW): Rosy stores variable v as the monomial with exponent w there.
pub fn runtime_weights(rt: &TaylorRuntime) -> Vec<u32> {
    (0..rt.config.num_vars)
        .map(|v| rt.monomial_list[rt.variable_indices[v] as usize].exponents[v] as u32)
        .collect()
}

/// The current setup's COSY numbering, as Rosy monomial indices.
pub struct CosyNumbering {
    /// Rosy monomial index of COSY number k at entry k-1.
    pub rosy_index: Vec<u32>,
    /// COSY number (from 1) of each Rosy monomial index.
    pub cosy_number: Vec<u32>,
}

thread_local! {
    /// (DAINI order, weights) -> numbering.
    static NUMBERINGS: RefCell<HashMap<(u32, Vec<u32>), Rc<CosyNumbering>>> =
        RefCell::new(HashMap::new());
}

/// COSY's numbering of the monomials of the current DAINI setup (its order
/// and weights; DANOT does not change it, as in COSY, where it depends on
/// NOMAX only).
pub fn cosy_numbering(rt: &TaylorRuntime) -> Result<Rc<CosyNumbering>> {
    let key = (rt.init_order, runtime_weights(rt));
    if let Some(n) = NUMBERINGS.with(|c| c.borrow().get(&key).cloned()) {
        return Ok(n);
    }
    let nv = rt.config.num_vars;
    let list = cosy_monomials_weighted(key.0, &key.1);
    if list.len() != rt.num_monomials {
        bail!(
            "COSY numbering: {} monomials, but Rosy's setup has {}",
            list.len(),
            rt.num_monomials
        );
    }
    let mut rosy_index = Vec::with_capacity(list.len());
    let mut cosy_number = vec![0u32; list.len()];
    for (k, e) in list.iter().enumerate() {
        let mut exps = [0u8; super::MAX_VARS];
        exps[..nv].copy_from_slice(e);
        let Some(&i) = rt.monomial_index.get(&Monomial::new(exps)) else {
            bail!("COSY numbering: monomial {e:?} is not in Rosy's setup");
        };
        rosy_index.push(i);
        cosy_number[i as usize] = k as u32 + 1;
    }
    let n = Rc::new(CosyNumbering {
        rosy_index,
        cosy_number,
    });
    NUMBERINGS.with(|c| c.borrow_mut().insert(key, n.clone()));
    Ok(n)
}

/// COSY's DACHK: the DA setup `params` (order, number of variables, then
/// optionally the weights, as WRITEM stores them in its last argument)
/// must match the current DAINI setup. `name` is the statement, for the
/// message.
pub fn check_da_setup(rt: &TaylorRuntime, params: &[f64], name: &str) -> Result<()> {
    let nv = rt.config.num_vars;
    if params.len() < 2 {
        bail!(
            "{name}: the DA setup argument must be a vector (order & number of variables), \
             got {} number(s)",
            params.len()
        );
    }
    let (order, vars) = (params[0].round(), params[1].round());
    if order != rt.init_order as f64 || vars != nv as f64 {
        bail!(
            "{name}: DAINI setup incompatible: the argument has order {order} and {vars} \
             variables, DAINI has order {} and {nv} variables",
            rt.init_order
        );
    }
    for (v, &w) in runtime_weights(rt).iter().enumerate() {
        let given = params.get(2 + v).map_or(1.0, |x| x.round());
        if given != w as f64 {
            bail!(
                "{name}: DA weight mismatches: DAINI weight of variable {} is {w}, \
                 the argument gives {given}",
                v + 1
            );
        }
    }
    Ok(())
}

/// The DA setup WRITEM stores: order, number of variables, and the weights
/// when any is not 1 (COSY's WRITEM: NOMAX, NVMAX, IEW if LEW).
pub fn da_setup(rt: &TaylorRuntime) -> Vec<f64> {
    let w = runtime_weights(rt);
    let mut out = vec![rt.init_order as f64, rt.config.num_vars as f64];
    if w.iter().any(|&x| x != 1) {
        out.extend(w.iter().map(|&x| x as f64));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes an exponent table as digit strings, "00 10 01" for x1 = 10.
    fn digits(list: &[Vec<u8>]) -> String {
        list.iter()
            .map(|e| e.iter().map(|x| x.to_string()).collect::<String>())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Full DACODE tables from Intel COSY 10.2 (fx_monomial_num*.fox:
    /// `DAINI NO NV 0 NM; DACODE NO&NV 400 R;`, R(k) printed for every k).
    #[test]
    fn numbering_matches_cosy_dacode() {
        let cosy: [(u32, usize, &str); 10] = [
            (1, 1, "0 1"),
            (5, 1, "0 1 2 3 4 5"),
            (1, 2, "00 10 01"),
            (
                6,
                2,
                "00 10 20 30 40 50 60 01 11 21 31 41 51 02 12 22 32 42 03 13 23 33 04 14 \
                 24 05 15 06",
            ),
            (3, 2, "00 10 20 30 01 11 21 02 12 03"),
            (1, 3, "000 100 010 001"),
            (
                4,
                3,
                "000 100 010 200 110 020 300 210 120 030 400 310 220 130 040 001 101 011 \
                 201 111 021 301 211 121 031 002 102 012 202 112 022 003 103 013 004",
            ),
            (
                2,
                4,
                "0000 1000 0100 2000 1100 0200 0010 1010 0110 0001 1001 0101 0020 0011 0002",
            ),
            (1, 6, "000000 100000 010000 001000 000100 000010 000001"),
            (
                2,
                7,
                "0000000 1000000 0100000 0010000 0001000 2000000 1100000 0200000 1010000 \
                 0110000 0020000 1001000 0101000 0011000 0002000 0000100 1000100 0100100 \
                 0010100 0001100 0000010 1000010 0100010 0010010 0001010 0000001 1000001 \
                 0100001 0010001 0001001 0000200 0000110 0000020 0000101 0000011 0000002",
            ),
        ];
        for (no, nv, want) in cosy {
            let want: String = want.split_whitespace().collect::<Vec<_>>().join(" ");
            assert_eq!(digits(&cosy_monomials(no, nv)), want, "DAINI {no} {nv}");
        }
        // DAINI 3 6 (84 monomials): COSY's numbers 1-4, 11, 20, 21, 31,
        // 41, 51, 52, 74, 75 and 84, from the full table
        // COSY printed.
        let m36 = digits(&cosy_monomials(3, 6));
        let m36: Vec<&str> = m36.split(' ').collect();
        assert_eq!(m36.len(), 84);
        for (k, e) in [
            (1, "000000"),
            (2, "100000"),
            (3, "010000"),
            (4, "001000"),
            (11, "300000"),
            (20, "003000"),
            (21, "000100"),
            (31, "000010"),
            (41, "000001"),
            (51, "000200"),
            (52, "100200"),
            (74, "001002"),
            (75, "000300"),
            (84, "000003"),
        ] {
            assert_eq!(m36[k - 1], e, "DAINI 3 6, number {k}");
        }
    }

    /// DANOTW 1 2 1, DAINI 4 3 in Intel COSY 10.2 (fx_monomial_w.fox):
    /// x2 has weight 2 and is stored with exponent 2.
    #[test]
    fn weighted_numbering_matches_cosy_dacode() {
        assert_eq!(
            digits(&cosy_monomials_weighted(4, &[1, 2, 1])),
            "000 100 200 020 300 120 400 220 040 001 101 201 021 301 121 002 102 \
             202 022 003 103 004"
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        );
    }

    /// Larger setups: numbers COSY wrote in binary files and WRITEM arrays
    /// (DAINI 3 3, 3 8, 2 5, 2 6), and every monomial exactly once.
    #[test]
    fn numbering_spot_checks_and_completeness() {
        let m33 = cosy_monomials(3, 3);
        assert_eq!(m33.len(), 20);
        for (k, e) in [
            (1, [0, 0, 0]),
            (2, [1, 0, 0]),
            (5, [1, 1, 0]),
            (13, [0, 1, 1]),
            (17, [0, 0, 2]),
            (20, [0, 0, 3]),
        ] {
            assert_eq!(m33[k - 1], e, "DAINI 3 3, number {k}");
        }
        let m38 = cosy_monomials(3, 8);
        assert_eq!(m38.len(), 165);
        assert_eq!(m38[10], [0, 0, 2, 0, 0, 0, 0, 0]);
        assert_eq!(m38[11], [1, 0, 0, 1, 0, 0, 0, 0]);
        assert_eq!(m38[35], [0, 0, 0, 0, 1, 0, 0, 0]);
        let m25 = cosy_monomials(2, 5);
        assert_eq!(m25.len(), 21);
        assert_eq!(m25[7], [1, 0, 1, 0, 0]);
        assert_eq!(m25[18], [0, 0, 0, 2, 0]);
        let m26 = cosy_monomials(2, 6);
        for (k, e) in [
            (3, [0, 1, 0, 0, 0, 0]),
            (12, [1, 0, 0, 1, 0, 0]),
            (19, [0, 0, 0, 0, 0, 1]),
            (22, [0, 0, 1, 0, 0, 1]),
        ] {
            assert_eq!(m26[k - 1], e, "DAINI 2 6, number {k}");
        }
        for (no, nv) in [(4, 7), (12, 1), (10, 2), (3, 9)] {
            let mut all = cosy_monomials(no, nv);
            let n = all.len();
            all.sort();
            all.dedup();
            assert_eq!(all.len(), n, "DAINI {no} {nv}: duplicates");
            let binom = (1..=nv as u64).fold(1u64, |a, i| a * (no as u64 + i) / i);
            assert_eq!(n as u64, binom, "DAINI {no} {nv}: count");
        }
    }
}
