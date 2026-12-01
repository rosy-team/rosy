//! Strict mode reports a write into an array element that is discarded
//! (rosy-team/rosy#123 finding 61). COSY passes an array element to a
//! procedure as a copy, so `STCRE '5' Z(2)` leaves `Z(2)` unchanged
//! (Intel COSY 10.2, see the `elemcopy_*` construct cases). Rosy copies
//! that; with `ROSY_STRICT=1` the program stops at such a call, naming
//! the procedure and the element, like strict mode's other reports of
//! values thrown away. Plain destinations, elements used as inputs and
//! elements given to user procedures are not reported.
//!
//! Its own test binary: `ROSY_STRICT` is read once per process.

use std::sync::Once;

fn strict() {
    static SET: Once = Once::new();
    // SAFETY: set once, before any program of this binary reads it.
    SET.call_once(|| unsafe { std::env::set_var("ROSY_STRICT", "1") });
}

const DISCARDED: &str = "ROSY_STRICT: lossy coercion: ";

#[test]
#[should_panic(
    expected = "STCRE writes into the array element Z(2), which COSY passes as a copy: \
                the write is discarded and Z(2) keeps its value"
)]
fn assigned_output_element() {
    strict();
    rosy_macros::rosy!(cosy, "BEGIN; VARIABLE Z 1 3; STCRE '5' Z(2); END;");
}

/// The `&mut` path (DA procedures), an index expression.
#[test]
#[should_panic(expected = "DAPEE writes into the array element Z(I+1)")]
fn mut_ref_output_element() {
    strict();
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE Z 1 3; VARIABLE I 1; VARIABLE X 100; VARIABLE NM 1; \
         DAINI 2 1 0 NM; X := 1+DA(1); I := 1; DAPEE X 1 Z(I+1); END;"
    );
}

#[test]
#[should_panic(expected = "VELGET writes into the array element M(2,3)")]
fn two_dimensional_element_dynamic() {
    strict();
    rosy_macros::rosy!(
        cosy,
        dynamic,
        "BEGIN; VARIABLE M 1 2 3; VARIABLE V 10; V := 1&2&3; VELGET V 3 M(2,3); END;"
    );
}

#[test]
#[should_panic(expected = "READM writes into the array element Y(3)")]
fn readm_element() {
    strict();
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE X 1; VARIABLE Y 10 3; VARIABLE VI 10; VARIABLE DPAR 10; \
         VARIABLE DP 1 20; VARIABLE IN 1 20; X := 2.5; \
         WRITEM X VI 20 DP IN DPAR; READM Y(3) VI 20 DP IN DPAR; END;"
    );
}

/// Rosy syntax, a typed string array inside a procedure.
#[test]
#[should_panic(expected = "SUBSTR writes into the array element S(J)")]
fn typed_element_in_procedure() {
    strict();
    rosy_macros::rosy!(
        "BEGIN; VARIABLE (ST 2) S; VARIABLE (RE) K; \
         PROCEDURE P A (ST 2) J (RE); SUBSTR 'HELLO' 2 3 S(J); ENDPROCEDURE; \
         K := 2; P S K; END;"
    );
}

/// Nothing is discarded here, so strict mode lets it run: plain outputs
/// get the values, an element read as an input is fine, and a user
/// procedure given an element (also a copy in COSY) is not reported.
#[test]
fn plain_outputs_and_inputs_run() {
    strict();
    let out = rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE Z 1 3; VARIABLE S 80 2; VARIABLE W 1; VARIABLE T 80; \
         VARIABLE X 100; VARIABLE D 1; VARIABLE NM 1; \
         PROCEDURE SETP A; A := 42; ENDPROCEDURE; \
         DAINI 2 1 0 NM; X := 1+3*DA(1); S(1) := '7.5'; \
         STCRE S(1) W; SUBSTR S(1) 1 1 T; DAPEE X 1 D; SETP Z(2); \
         WRITE 6 W T D Z(2); END;"
    );
    let lines: Vec<&str> = out.lines().map(str::trim).collect();
    assert_eq!(
        lines,
        [
            "7.500000000000000",
            "7",
            "3.000000000000000",
            "0.000000000000000"
        ],
        "{out}"
    );
    assert!(!out.contains(DISCARDED));
}
