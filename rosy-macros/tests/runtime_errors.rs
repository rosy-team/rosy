//! Programs that COSY stops with an error must stop in Rosy too
//! (rosy-team/rosy#123). Each test quotes Intel COSY 10.2's message; the
//! construct suite can't hold these, since a case's program must succeed.
//! `dynamic` runs the same program with every variable typed ANY.

// ---- INTPOL (finding 3) -------------------------------------------------

/// COSY: `$$$ ERROR IN INTPOL, ORDER IS OUT OF BOUND / ORDER, BOUND = 0, 10`.
#[test]
#[should_panic(expected = "order is out of bound")]
fn intpol_order_zero() {
    rosy_macros::rosy!(cosy, "BEGIN; VARIABLE C 1 8; INTPOL C 0; END;");
}

#[test]
#[should_panic(expected = "order is out of bound")]
fn intpol_order_eleven() {
    rosy_macros::rosy!(cosy, "BEGIN; VARIABLE C 1 30; INTPOL C 11; END;");
}

#[test]
#[should_panic(expected = "order is out of bound")]
fn intpol_order_zero_dynamic() {
    rosy_macros::rosy!(cosy, dynamic, "BEGIN; VARIABLE C 1 8; INTPOL C 0.9; END;");
}

/// COSY: `$$$ ERROR IN INTPOL, ARRAY HAS INSUFFICIENT LENGTH` (5 entries, N = 2).
#[test]
#[should_panic(expected = "insufficient length")]
fn intpol_array_too_short() {
    rosy_macros::rosy!(cosy, "BEGIN; VARIABLE D 1 5; INTPOL D 2; END;");
}

#[test]
#[should_panic(expected = "insufficient length")]
fn intpol_array_too_short_dynamic() {
    rosy_macros::rosy!(cosy, dynamic, "BEGIN; VARIABLE D 1 5; INTPOL D 2; END;");
}

/// The control: a 6-entry array is exactly long enough for N = 2.
#[test]
fn intpol_array_exact_length() {
    let out = rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE D 1 6; INTPOL D 2; WRITE 6 D(2) D(6); END;"
    );
    assert_eq!(
        out.lines().map(str::trim).collect::<Vec<_>>(),
        ["1.875000000000000", "0.3750000000000000"]
    );
}

// ---- DA / CD ^ (finding 5) ----------------------------------------------
// COSY rejects DA^RE altogether (`$$$ ERROR IN OPERATOR ^, LEFT ARGUMENT HAS
// WRONG TYPE: DA`); Rosy keeps whole exponents 0..255 and rejects the rest.

#[test]
#[should_panic(expected = "must be a whole number from 0 to 255")]
fn da_pow_negative() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE N 1; VARIABLE X 100; DAINI 3 1 0 N; X := (2+DA(1))^(-1); WRITE 6 X; END;"
    );
}

#[test]
#[should_panic(expected = "must be a whole number from 0 to 255")]
fn da_pow_half() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE N 1; VARIABLE X 100; DAINI 3 1 0 N; X := (2+DA(1))^0.5; WRITE 6 X; END;"
    );
}

#[test]
#[should_panic(expected = "must be a whole number from 0 to 255")]
fn da_pow_256_dynamic() {
    rosy_macros::rosy!(
        cosy,
        dynamic,
        "BEGIN; VARIABLE N 1; VARIABLE X 100; DAINI 3 1 0 N; X := (2+DA(1))^256; WRITE 6 X; END;"
    );
}

#[test]
#[should_panic(expected = "must be a whole number from 0 to 255")]
fn cd_pow_fraction() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE N 1; VARIABLE Z 200; DAINI 3 1 0 N; Z := (CM(1&1)+DA(1))^2.5; WRITE 6 Z; END;"
    );
}

// ---- array and vector bounds (findings 4, 12, 13) -----------------------
// COSY: `$$$ ARRAY INDEX 1 OUT OF BOUND / INDEX, BOUND = 4, 3` for arrays,
// `$$$ ERROR IN VELSET (VELGET), INDEX IS OUT OF BOUND / INDEX, BOUND = 4, 3`
// for vectors; `R|2` on a real is VELGET's error with bound 1. Rosy used to
// read 0 and to grow the array. Indices are rounded first (A(3.49) is A(3),
// A(3.5) is A(4)).

#[test]
#[should_panic(expected = "ARRAY INDEX OUT OF BOUND: index 4 of 'A', bound 3")]
fn array_read_past_end() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE A 1 3; VARIABLE X 1; A(3) := 3; X := A(4); WRITE 6 X; END;"
    );
}

#[test]
#[should_panic(expected = "ARRAY INDEX OUT OF BOUND: index 4 of 'A', bound 3")]
fn array_read_rounds_up_past_end() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE A 1 3; VARIABLE X 1; A(3) := 3; X := A(3.5); WRITE 6 X; END;"
    );
}

#[test]
#[should_panic(expected = "ARRAY INDEX OUT OF BOUND: index 0 of 'A', bound 3")]
fn array_read_index_zero() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE A 1 3; VARIABLE X 1; A(1) := 1; X := A(0.4); WRITE 6 X; END;"
    );
}

#[test]
#[should_panic(expected = "ARRAY INDEX OUT OF BOUND: index 4 of 'A', bound 3")]
fn array_read_past_end_dynamic() {
    rosy_macros::rosy!(
        cosy,
        dynamic,
        "BEGIN; VARIABLE A 1 3; VARIABLE X 1; A(3) := 3; X := A(4); WRITE 6 X; END;"
    );
}

#[test]
#[should_panic(expected = "ARRAY INDEX OUT OF BOUND: index 3 of 'B', bound 2")]
fn array_2d_read_past_end() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE B 1 2 3; VARIABLE X 1; B(1,1) := 1; X := B(3,1); WRITE 6 X; END;"
    );
}

#[test]
#[should_panic(expected = "OUT OF BOUND: index 4")]
fn array_2d_inner_read_past_end() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE B 1 2 3; VARIABLE X 1; B(1,1) := 1; X := B(1,4); WRITE 6 X; END;"
    );
}

#[test]
#[should_panic(expected = "ARRAY INDEX OUT OF BOUND: index 4 of 'A', bound 3")]
fn array_write_past_end() {
    rosy_macros::rosy!(cosy, "BEGIN; VARIABLE A 1 3; A(4) := 7; WRITE 6 A(3); END;");
}

#[test]
#[should_panic(expected = "ARRAY INDEX OUT OF BOUND: index 4 of 'A', bound 3")]
fn array_write_past_end_dynamic() {
    rosy_macros::rosy!(
        cosy,
        dynamic,
        "BEGIN; VARIABLE A 1 3; A(4) := 7; WRITE 6 A(3); END;"
    );
}

/// The same through a procedure argument.
#[test]
#[should_panic(expected = "ARRAY INDEX OUT OF BOUND: index 4")]
fn array_read_past_end_in_procedure() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE A 1 3; PROCEDURE P Q; WRITE 6 Q(4); ENDPROCEDURE; A(3) := 3; P A; END;"
    );
}

#[test]
#[should_panic(expected = "ARRAY INDEX OUT OF BOUND: index 4 of 'V', bound 3")]
fn velset_past_end() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE V 10; V := 1&2&3; VELSET V 4 9; WRITE 6 V; END;"
    );
}

#[test]
#[should_panic(expected = "ARRAY INDEX OUT OF BOUND: index 4 of 'V', bound 3")]
fn velset_past_end_dynamic() {
    rosy_macros::rosy!(
        cosy,
        dynamic,
        "BEGIN; VARIABLE V 10; V := 1&2&3; VELSET V 4 9; WRITE 6 V; END;"
    );
}

#[test]
#[should_panic(expected = "VELGET: index is out of bound: index 4, bound 3")]
fn velget_past_end() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE V 10; VARIABLE X 1; V := 1&2&3; VELGET V 4 X; WRITE 6 X; END;"
    );
}

/// COSY: `INDEX, BOUND = 0, 3` for VELGET V 0.4 (rounded to 0).
#[test]
#[should_panic(expected = "VELGET: index is out of bound: index 0, bound 3")]
fn velget_rounds_to_zero() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE V 10; VARIABLE X 1; V := 1&2&3; VELGET V 0.4 X; WRITE 6 X; END;"
    );
}

#[test]
#[should_panic(expected = "VELGET: index is out of bound: index 4, bound 3")]
fn velget_past_end_dynamic() {
    rosy_macros::rosy!(
        cosy,
        dynamic,
        "BEGIN; VARIABLE V 10; VARIABLE X 1; V := 1&2&3; VELGET V 3.5 X; WRITE 6 X; END;"
    );
}

/// COSY: `$$$ ERROR IN VELGET, INDEX IS OUT OF BOUND / INDEX, BOUND = 2, 1`.
#[test]
#[should_panic(expected = "VELGET: index is out of bound: index 2, bound 1")]
fn real_extract_index_two() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE R 1; R := 5; WRITE 6 R|1; WRITE 6 R|2; END;"
    );
}

/// R|1.5 rounds to 2 (COSY: the same error).
#[test]
#[should_panic(expected = "VELGET: index is out of bound: index 2, bound 1")]
fn real_extract_rounds_to_two() {
    rosy_macros::rosy!(cosy, "BEGIN; VARIABLE R 1; R := 5; WRITE 6 R|1.5; END;");
}

#[test]
#[should_panic(expected = "index is out of bound")]
fn real_extract_index_zero_dynamic() {
    rosy_macros::rosy!(
        cosy,
        dynamic,
        "BEGIN; VARIABLE R 1; R := 5; WRITE 6 R|0; END;"
    );
}

/// Controls: the last element and the unsized array that grows.
#[test]
fn bounds_controls() {
    let out = rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE A 1 3; VARIABLE V 10; VARIABLE X 1; VARIABLE R 1; \
         A(1) := 1; A(2) := 2; A(3) := 3; V := 1&2&3; R := 5; \
         VELSET V 3 9; VELGET V 3.49 X; WRITE 6 A(3.49) X R|1.49 V|3; END;"
    );
    assert_eq!(
        out.lines().map(str::trim).collect::<Vec<_>>(),
        [
            "3.000000000000000",
            "9.000000000000000",
            "5.000000000000000",
            "9.000000000000000"
        ]
    );
    let grown = rosy_macros::rosy!(
        r#"
        BEGIN;
            VARIABLE X;
            X(1) := 1; X(3) := 3;
            WRITE 6 X(3);
        END;
        "#
    );
    assert_eq!(grown.trim(), "3.000000000000000");
}

// ---- C|i rounds its index (finding 13) ---------------------------------

/// C|2.5 rounds to 3: not a part of a complex number.
#[test]
#[should_panic(expected = "Complex number index must be 1 (real) or 2 (imaginary)")]
fn complex_extract_rounds_to_three() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE C 2; C := CM(3&4); WRITE 6 C|2.5; END;"
    );
}

// ---- An array element as an intrinsic procedure's output (finding 61) ----
// The element is handed over as a copy, but its index is still checked:
// COSY stops with `$$$ ARRAY INDEX 1 OUT OF BOUND / INDEX, BOUND = 5, 4`
// for `DAPEE X 1 Z(5)` after `DAPEE X 1 Z(4)` ran, and with
// `INDEX, BOUND = 0, 4` for `STCRE '1' Z(0)`.

#[test]
#[should_panic(expected = "ARRAY INDEX OUT OF BOUND: index 5 of 'Z', bound 4")]
fn element_output_past_end() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE Z 1 4; VARIABLE X 100; VARIABLE NM 1; DAINI 2 1 0 NM; \
         X := 1+DA(1); DAPEE X 1 Z(4); DAPEE X 1 Z(5); END;"
    );
}

#[test]
#[should_panic(expected = "ARRAY INDEX OUT OF BOUND: index 0 of 'Z', bound 4")]
fn element_output_index_zero() {
    rosy_macros::rosy!(cosy, "BEGIN; VARIABLE Z 1 4; STCRE '1' Z(0); END;");
}

#[test]
#[should_panic(expected = "ARRAY INDEX OUT OF BOUND: index 5 of 'Z', bound 4")]
fn element_output_past_end_dynamic() {
    rosy_macros::rosy!(
        cosy,
        dynamic,
        "BEGIN; VARIABLE Z 1 4; VARIABLE I 1; I := 4; STCRE '1' Z(I); STCRE '1' Z(I+1); END;"
    );
}
