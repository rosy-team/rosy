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

// ---- DA|r / CD|r with a negative exponent (finding 59) ------------------
// COSY's DAPIC rounds each exponent with NINT and stops on one below zero:
// `$$$ ERROR IN DAPIC, NEGATIVE EXPONENT IS GIVEN` (Intel COSY 10.2, probes
// fx_dynrt_dapicneg1..4). -0.4999 rounds to 0 and reads the constant part:
// that control is in the construct case extract_da_exponent.

/// COSY: `F|(-0.4999)` is fine, then `F|(-0.5)` stops (probe fx_dynrt_dapicneg1).
#[test]
#[should_panic(expected = "ERROR IN DAPIC, NEGATIVE EXPONENT IS GIVEN")]
fn da_extract_negative_half() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE N 1; VARIABLE F 100; DAINI 3 2 0 N; F := 10+DA(1)+5*DA(2); \
         WRITE 6 F|(-0.5); END;"
    );
}

/// The same through a variable on the dynamic path (probe fx_dynrt_dapicneg4).
#[test]
#[should_panic(expected = "ERROR IN DAPIC, NEGATIVE EXPONENT IS GIVEN")]
fn da_extract_negative_half_dynamic() {
    rosy_macros::rosy!(
        cosy,
        dynamic,
        "BEGIN; VARIABLE N 1; VARIABLE F 100; VARIABLE B 1; DAINI 3 2 0 N; \
         F := 10+DA(1)+5*DA(2); B := 0-0.5; WRITE 6 F|B; END;"
    );
}

/// A vector index with one negative exponent (probe fx_dynrt_dapicneg2).
#[test]
#[should_panic(expected = "ERROR IN DAPIC, NEGATIVE EXPONENT IS GIVEN")]
fn da_extract_negative_vector_exponent() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE N 1; VARIABLE F 100; DAINI 3 2 0 N; F := 10+DA(1)+5*DA(2); \
         WRITE 6 F|(1&-0.6); END;"
    );
}

#[test]
#[should_panic(expected = "ERROR IN DAPIC, NEGATIVE EXPONENT IS GIVEN")]
fn da_extract_negative_vector_exponent_dynamic() {
    rosy_macros::rosy!(
        cosy,
        dynamic,
        "BEGIN; VARIABLE N 1; VARIABLE F 100; DAINI 3 2 0 N; F := 10+DA(1)+5*DA(2); \
         WRITE 6 F|(1&-0.6); END;"
    );
}

/// A CD (probe fx_dynrt_dapicneg3: `Z|1` prints, `Z|(-1)` stops).
#[test]
#[should_panic(expected = "ERROR IN DAPIC, NEGATIVE EXPONENT IS GIVEN")]
fn cd_extract_negative_exponent() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE N 1; VARIABLE Z 200; DAINI 3 2 0 N; Z := CM(1&2)+CD(1); \
         WRITE 6 Z|(-1); END;"
    );
}

#[test]
#[should_panic(expected = "ERROR IN DAPIC, NEGATIVE EXPONENT IS GIVEN")]
fn cd_extract_negative_exponent_dynamic() {
    rosy_macros::rosy!(
        cosy,
        dynamic,
        "BEGIN; VARIABLE N 1; VARIABLE Z 200; DAINI 3 2 0 N; Z := CM(1&2)+CD(1); \
         WRITE 6 Z|(-1); END;"
    );
}

/// A CD with a vector index: DAPIC checks every exponent before it looks at
/// the type of the series (`mpi_dafox.f`, SUBROUTINE DAPIC), so this stops too.
#[test]
#[should_panic(expected = "ERROR IN DAPIC, NEGATIVE EXPONENT IS GIVEN")]
fn cd_extract_negative_vector_exponent() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE N 1; VARIABLE Z 200; DAINI 3 2 0 N; Z := CM(1&2)+CD(1); \
         WRITE 6 Z|(0&-1.5); END;"
    );
}

// ---- COSY's DADER, DASCL, DASGN, DANORO, DANORS (finding 36) ------------
// Each message is Intel COSY 10.2's for the same program (probes
// fx_daforms_der.fox, fx_daforms_scl.fox, fx_daforms_sgn.fox,
// fx_daforms_nor.fox and fx_daforms_e1..e6.fox). F = 1 + x1, nv = 3.

/// COSY: `$$$ ERROR IN DADER, VARIABLE NUMBER IS 0` (0.4 rounds to 0).
#[test]
#[should_panic(expected = "$$$ ERROR IN DADER, VARIABLE NUMBER IS 0")]
fn dader_cosy_variable_zero() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE NM 1; VARIABLE F 200; VARIABLE G 200; DAINI 4 3 0 NM;
         F := 1 + DA(1); DADER 0.4 F G; WRITE 6 G; END;"
    );
}

#[test]
#[should_panic(expected = "$$$ ERROR IN DADER, VARIABLE NUMBER IS 0")]
fn dader_cosy_variable_zero_dynamic() {
    rosy_macros::rosy!(
        cosy,
        dynamic,
        "BEGIN; VARIABLE NM 1; VARIABLE F 200; VARIABLE G 200; DAINI 4 3 0 NM;
         F := 1 + DA(1); DADER -0.4 F G; WRITE 6 G; END;"
    );
}

/// The control next to it: -0.6 rounds to -1, which means x1.
#[test]
fn dader_cosy_variable_minus_point_six() {
    let out = rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE NM 1; VARIABLE F 200; VARIABLE G 200; DAINI 4 3 0 NM;
         F := 1 + 2*DA(1); DADER -0.6 F G; WRITE 6 CONS(G); END;"
    );
    assert_eq!(out.trim(), "2.000000000000000");
}

/// COSY: `$$$ ERROR IN DASCL, VARIABLE IS OUT OF RANGE / VARIABLE INDEX,
/// BOUND = 4 , 3`.
#[test]
#[should_panic(
    expected = "$$$ ERROR IN DASCL, VARIABLE IS OUT OF RANGE\n    VARIABLE INDEX, BOUND = 4, 3"
)]
fn dascl_cosy_variable_above_nv() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE NM 1; VARIABLE F 200; VARIABLE G 200; DAINI 4 3 0 NM;
         F := 1 + DA(1); DASCL F 3.5 2 G; WRITE 6 G; END;"
    );
}

/// COSY: `... VARIABLE INDEX, BOUND = 0 , 3`.
#[test]
#[should_panic(expected = "VARIABLE INDEX, BOUND = 0, 3")]
fn dascl_cosy_variable_zero_dynamic() {
    rosy_macros::rosy!(
        cosy,
        dynamic,
        "BEGIN; VARIABLE NM 1; VARIABLE F 200; VARIABLE G 200; DAINI 4 3 0 NM;
         F := 1 + DA(1); DASCL F 0 2 G; WRITE 6 G; END;"
    );
}

/// COSY: `$$$ ERROR, VARIABLE 23 HAS WRONG TYPE: CD`.
#[test]
#[should_panic(expected = "HAS WRONG TYPE: CD")]
fn dascl_cosy_cd_input() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE NM 1; VARIABLE F 200; VARIABLE G 200; DAINI 4 3 0 NM;
         G := CD(1); DASCL G 1 2 F; WRITE 6 F; END;"
    );
}

/// COSY: `$$$ ERROR, VARIABLE 31 HAS WRONG TYPE: RE`.
#[test]
#[should_panic(expected = "HAS WRONG TYPE: RE")]
fn dasgn_cosy_real_input() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE NM 1; VARIABLE X 1; VARIABLE C 1 6; VARIABLE G 200;
         DAINI 4 3 0 NM; X := 3; DASGN X 1 C G; WRITE 6 G; END;"
    );
}

/// COSY: `$$$ ERROR IN DASGN, 2ND ARGUMENT > DA DIMENSION NVMAX 3`.
#[test]
#[should_panic(expected = "$$$ ERROR IN DASGN, 2ND ARGUMENT > DA DIMENSION NVMAX 3")]
fn dasgn_cosy_count_above_nv() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE NM 1; VARIABLE F 200; VARIABLE S 1 4; VARIABLE G 200;
         DAINI 4 3 0 NM; F := 1 + DA(1); DASGN F 3.5 S G; WRITE 6 G; END;"
    );
}

#[test]
#[should_panic(expected = "$$$ ERROR IN DASGN, 2ND ARGUMENT > DA DIMENSION NVMAX 3")]
fn dasgn_cosy_count_above_nv_dynamic() {
    rosy_macros::rosy!(
        cosy,
        dynamic,
        "BEGIN; VARIABLE NM 1; VARIABLE F 200; VARIABLE S 1 4; VARIABLE G 200;
         DAINI 4 3 0 NM; F := 1 + DA(1); DASGN F 4 S G; WRITE 6 G; END;"
    );
}

/// S shorter than n: COSY writes past the array; Rosy stops.
#[test]
#[should_panic(expected = "ARRAY INDEX OUT OF BOUND: index 3, bound 2")]
fn dasgn_cosy_sign_array_too_short() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE NM 1; VARIABLE F 200; VARIABLE S 1 2; VARIABLE G 200;
         DAINI 4 3 0 NM; F := 1 + DA(1); DASGN F 3 S G; WRITE 6 G; END;"
    );
}

/// COSY: `$$$ ERROR IN DANORO, 4TH ARGUMENT IS NOT ARRAY.`
#[test]
#[should_panic(expected = "$$$ ERROR IN DANORO, 4TH ARGUMENT IS NOT ARRAY.")]
fn danoro_cosy_norms_not_array() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE NM 1; VARIABLE F 200; VARIABLE X 1; VARIABLE N 1;
         DAINI 4 3 0 NM; F := 1 + DA(1); DANORO F 1 6 X N; WRITE 6 N; END;"
    );
}

#[test]
#[should_panic(expected = "$$$ ERROR IN DANORO, 4TH ARGUMENT IS NOT ARRAY.")]
fn danoro_cosy_norms_not_array_dynamic() {
    rosy_macros::rosy!(
        cosy,
        dynamic,
        "BEGIN; VARIABLE NM 1; VARIABLE F 200; VARIABLE X 1; VARIABLE N 1;
         DAINI 4 3 0 NM; F := 1 + DA(1); DANORO F 1 6 X N; WRITE 6 N; END;"
    );
}

/// COSY: `$$$ ERROR IN DANORS, VARIABLE IS OUT OF RANGE / VARIABLE INDEX,
/// BOUND = -1 , 3`.
#[test]
#[should_panic(
    expected = "$$$ ERROR IN DANORS, VARIABLE IS OUT OF RANGE\n    VARIABLE INDEX, BOUND = -1, 3"
)]
fn danors_cosy_variable_negative() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE NM 1; VARIABLE F 200; VARIABLE C 1 6; VARIABLE N 1;
         DAINI 4 3 0 NM; F := 1 + DA(1); DANORS F -1 6 C N; WRITE 6 N; END;"
    );
}

/// COSY: `... VARIABLE INDEX, BOUND = 4 , 3` (i = 0 is allowed; 4 is not).
#[test]
#[should_panic(
    expected = "$$$ ERROR IN DANORO, VARIABLE IS OUT OF RANGE\n    VARIABLE INDEX, BOUND = 4, 3"
)]
fn danoro_cosy_variable_above_nv() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE NM 1; VARIABLE F 200; VARIABLE C 1 6; VARIABLE N 1;
         DAINI 4 3 0 NM; F := 1 + DA(1); DANORO F 4 6 C N; WRITE 6 N; END;"
    );
}

/// COSY: `$$$ ERROR IN DANORS, 3RD ARGUMENT < (HIGHEST POWER)+1 = 5`
/// (3x1^4 - x1x2 + 2x1 has x1 power 4; m = 2.6 rounds to 3).
#[test]
#[should_panic(expected = "$$$ ERROR IN DANORS, 3RD ARGUMENT < (HIGHEST POWER)+1 = 5")]
fn danors_cosy_size_below_highest_power() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE NM 1; VARIABLE F 200; VARIABLE C 1 6; VARIABLE N 1;
         DAINI 4 3 0 NM;
         F := 3*DA(1)*DA(1)*DA(1)*DA(1) - DA(1)*DA(2) + 2*DA(1);
         DANORS F 1 4.4 C N; WRITE 6 N; END;"
    );
}

/// The control: m = 4.6 rounds to 5 = N+1.
#[test]
fn danors_cosy_size_exactly_highest_power_plus_one() {
    let out = rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE NM 1; VARIABLE F 200; VARIABLE C 1 6; VARIABLE N 1;
         DAINI 4 3 0 NM;
         F := 3*DA(1)*DA(1)*DA(1)*DA(1) - DA(1)*DA(2) + 2*DA(1);
         DANORS F 1 4.6 C N; WRITE 6 N C(2) C(5); END;"
    );
    assert_eq!(
        out.lines().map(str::trim).collect::<Vec<_>>(),
        [
            "4.000000000000000",
            "3.000000000000000",
            "3.000000000000000"
        ]
    );
}

/// A vector is not an array either: COSY stops with the same message
/// (probe fx_daforms_e7.fox). Typed only: in an untyped cell a vector is
/// stored as an array of reals, so the dynamic path cannot tell them apart.
#[test]
#[should_panic(expected = "$$$ ERROR IN DANORO, 4TH ARGUMENT IS NOT ARRAY.")]
fn danoro_cosy_norms_vector() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE NM 1; VARIABLE F 200; VARIABLE V 10; VARIABLE N 1;
         DAINI 4 3 0 NM; F := 1 + DA(1); V := 7&8&9; DANORO F 1 6 V N; WRITE 6 N; END;"
    );
}

/// DASGN with a vector or a real as S: COSY writes the signs into the
/// variables declared after it (probes fx_daforms_e8.fox, e9.fox: with
/// `VARIABLE V 10; VARIABLE N 1; VARIABLE X 1`, N and X became -1). Rosy
/// cannot do that and stops.
#[test]
#[should_panic(
    expected = "$$$ ERROR IN DASGN, 3RD ARGUMENT IS NOT AN ARRAY OF 2 ELEMENTS (a VE is not an array"
)]
fn dasgn_cosy_signs_vector() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE NM 1; VARIABLE F 200; VARIABLE G 200; VARIABLE V 10;
         DAINI 4 3 0 NM; F := 1 - DA(1) - DA(2); V := 7&8&9; DASGN F 2 V G; WRITE 6 G; END;"
    );
}

#[test]
#[should_panic(
    expected = "$$$ ERROR IN DASGN, 3RD ARGUMENT IS NOT AN ARRAY OF 1 ELEMENTS (a RE is not an array"
)]
fn dasgn_cosy_signs_real() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE NM 1; VARIABLE F 200; VARIABLE G 200; VARIABLE X 1;
         DAINI 4 3 0 NM; F := 1 - DA(1) - DA(2); X := 5; DASGN F 1 X G; WRITE 6 G; END;"
    );
}

/// The control: with n = 0 COSY writes no sign, so a real S is fine and G
/// is a copy of F (1 - x1 - x2), X keeps 5.
#[test]
fn dasgn_cosy_signs_real_count_zero() {
    let out = rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE NM 1; VARIABLE F 200; VARIABLE G 200; VARIABLE X 1;
         DAINI 4 3 0 NM; F := 1 - DA(1) - DA(2); X := 5; DASGN F 0 X G;
         WRITE 6 X CONS(G) G; END;"
    );
    let lines: Vec<&str> = out.lines().map(str::trim).collect();
    assert_eq!(lines[0..2], ["5.000000000000000", "1.000000000000000"]);
    assert!(out.contains("-1.000000000000000       1   1 0  0"), "{out}");
    assert!(out.contains("-1.000000000000000       1   0 1  0"), "{out}");
}

/// S exactly n long is enough (the bound check is not off by one).
#[test]
fn dasgn_cosy_signs_exact_length() {
    let out = rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE NM 1; VARIABLE F 200; VARIABLE G 200; VARIABLE S 1 2;
         DAINI 4 3 0 NM; F := 1 - DA(1) + DA(2); DASGN F 2 S G; WRITE 6 S(1) S(2); END;"
    );
    assert_eq!(
        out.lines().map(str::trim).collect::<Vec<_>>(),
        ["-1.000000000000000", "1.000000000000000"]
    );
}

// ---- ST of a VE, DA or CD (fmt2 fixes) -----------------------------------
// COSY's ST converts only RE, ST, LO and CM. Intel COSY 10.2 stops with
// `$$$ ERROR IN FUNCTION ST    , ARGUMENT HAS WRONG TYPE: DA` (probe
// fx_fmt2_stda.fox), `...: CD` (fx_fmt2_stcd.fox) and `...: VE`
// (fx_fmt2_ve.fox); Rosy returned the WRITE text of the value.

#[test]
#[should_panic(expected = "ERROR IN FUNCTION ST, ARGUMENT HAS WRONG TYPE: DA")]
fn st_of_da() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE NM 1; VARIABLE F 100; VARIABLE S 80;
         DAINI 2 2 0 NM; F := 1 + DA(1); S := ST(F); WRITE 6 S; END;"
    );
}

#[test]
#[should_panic(expected = "ERROR IN FUNCTION ST, ARGUMENT HAS WRONG TYPE: DA")]
fn st_of_da_dynamic() {
    rosy_macros::rosy!(
        cosy,
        dynamic,
        "BEGIN; VARIABLE NM 1; VARIABLE F 100; VARIABLE S 80;
         DAINI 2 2 0 NM; F := 1 + DA(1); S := ST(F); WRITE 6 S; END;"
    );
}

/// A zero DA is still a DA.
#[test]
#[should_panic(expected = "ERROR IN FUNCTION ST, ARGUMENT HAS WRONG TYPE: DA")]
fn st_of_zero_da_in_write() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE NM 1; VARIABLE F 100;
         DAINI 2 2 0 NM; F := DA(1) - DA(1); WRITE 6 'A'&ST(F); END;"
    );
}

#[test]
#[should_panic(expected = "ERROR IN FUNCTION ST, ARGUMENT HAS WRONG TYPE: CD")]
fn st_of_cd() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE NM 1; VARIABLE F 200; VARIABLE S 80;
         DAINI 2 2 0 NM; F := CD(1) - CD(1); S := ST(F); WRITE 6 S; END;"
    );
}

#[test]
#[should_panic(expected = "ERROR IN FUNCTION ST, ARGUMENT HAS WRONG TYPE: CD")]
fn st_of_cd_dynamic() {
    rosy_macros::rosy!(
        cosy,
        dynamic,
        "BEGIN; VARIABLE NM 1; VARIABLE F 200; VARIABLE S 80;
         DAINI 2 2 0 NM; F := CM(1&2)*CD(1); S := ST(F); WRITE 6 S; END;"
    );
}

#[test]
#[should_panic(expected = "ERROR IN FUNCTION ST, ARGUMENT HAS WRONG TYPE: VE")]
fn st_of_ve() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE V 4; VARIABLE S 80; V := 1&2&3; S := ST(V); WRITE 6 S; END;"
    );
}

#[test]
#[should_panic(expected = "ERROR IN FUNCTION ST, ARGUMENT HAS WRONG TYPE: VE")]
fn st_of_ve_dynamic() {
    rosy_macros::rosy!(
        cosy,
        dynamic,
        "BEGIN; VARIABLE V 4; VARIABLE S 80; V := 1&2&3; S := ST(V); WRITE 6 S; END;"
    );
}

/// The controls: ST of a real, a logical, a CM and a string in the same
/// program run, with COSY's text (probe fx_fmt2_c_st.fox), typed and
/// dynamic; a DA and a vector are still written by WRITE.
#[test]
fn st_of_re_lo_cm_st_runs() {
    let want = "| 1.500000000000000|TRUE |(  1.00000000     ,-0.250000000     )|AB|\n";
    let typed = rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE NM 1; VARIABLE F 100; VARIABLE V 3; DAINI 2 2 0 NM;
         F := 1 + DA(1); V := 1&2;
         WRITE 6 '|'&ST(1.5)&'|'&ST(LO(1))&'|'&ST(CM(1&-0.25))&'|'&ST('AB')&'|';
         WRITE 6 F V; END;"
    );
    assert!(typed.starts_with(want), "{typed:?}");
    assert!(
        typed.contains("   1.000000       2.000000       \n"),
        "{typed:?}"
    );
    let dynamic = rosy_macros::rosy!(
        cosy,
        dynamic,
        "BEGIN; VARIABLE NM 1; VARIABLE F 100; VARIABLE V 3; DAINI 2 2 0 NM;
         F := 1 + DA(1); V := 1&2;
         WRITE 6 '|'&ST(1.5)&'|'&ST(LO(1))&'|'&ST(CM(1&-0.25))&'|'&ST('AB')&'|';
         WRITE 6 F V; END;"
    );
    assert_eq!(dynamic, typed);
}

// ---- LO of a real other than 0 or 1 -------------------------------------
// Intel COSY 10.2 (probes fx_conv_ve2/lo2.fox): LO(0.5) and LO(3) stop with
// `$$$ ERROR IN LO, ARGUMENT HAS TO BE 1 (TRUE) OR 0 (FALSE).`; LO(1),
// LO(0) and LO(-0) are TRUE, FALSE, FALSE (construct case
// ve_lo_cd_kinds.fox). Rosy gave TRUE for every nonzero real.

#[test]
#[should_panic(expected = "ERROR IN LO, ARGUMENT HAS TO BE 1 (TRUE) OR 0 (FALSE)")]
fn lo_of_half() {
    rosy_macros::rosy!(cosy, "BEGIN; VARIABLE W 1; W := LO(0.5); WRITE 6 W; END;");
}

#[test]
#[should_panic(expected = "ERROR IN LO, ARGUMENT HAS TO BE 1 (TRUE) OR 0 (FALSE)")]
fn lo_of_three_dynamic() {
    rosy_macros::rosy!(cosy, dynamic, "BEGIN; VARIABLE W 1; W := LO(3); WRITE 6 W; END;");
}

/// Just above 1 and just below 0 stop too: only exactly 1 and 0 pass.
#[test]
#[should_panic(expected = "ERROR IN LO, ARGUMENT HAS TO BE 1 (TRUE) OR 0 (FALSE)")]
fn lo_of_one_plus_ulp() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE R 1; R := 1+2.220446049250313E-16; WRITE 6 LO(R); END;"
    );
}

#[test]
#[should_panic(expected = "ERROR IN LO, ARGUMENT HAS TO BE 1 (TRUE) OR 0 (FALSE)")]
fn lo_of_negative_one_through_argument() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; PROCEDURE P X; WRITE 6 LO(X); ENDPROCEDURE; P 1; P -1; END;"
    );
}

// ---- DA / CD divided by an exact zero -----------------------------------
// Intel COSY 10.2 (probes fx_conv_div3/div4.fox): X/(-0) of a DA stops with
// `$$$ ERROR IN DADRE, DIVISOR IS ZERO`, a CD over CM(0&0) with `$$$ ERROR
// IN CDDCM, DIVISOR IS ZERO`. A divisor at or below DAEPS divides
// (construct case da_div_small_const.fox).

#[test]
#[should_panic(expected = "ERROR IN DADRE, DIVISOR IS ZERO")]
fn da_div_zero() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE N 1; VARIABLE X 100; DAINI 2 1 0 N; X := (3+DA(1))/0; WRITE 6 X; END;"
    );
}

#[test]
#[should_panic(expected = "ERROR IN DADRE, DIVISOR IS ZERO")]
fn da_div_negative_zero_dynamic() {
    rosy_macros::rosy!(
        cosy,
        dynamic,
        "BEGIN; VARIABLE N 1; VARIABLE X 100; DAINI 2 1 0 N; X := (3+DA(1))/(-0); WRITE 6 X; END;"
    );
}

#[test]
#[should_panic(expected = "ERROR IN CDDCM, DIVISOR IS ZERO")]
fn cd_div_complex_zero() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE N 1; VARIABLE X 100; DAINI 2 1 0 N; X := (3+DA(1))*CM(0&1); X := X/CM(0&0); WRITE 6 X; END;"
    );
}

// ---- -A of a whole array ------------------------------------------------
// COSY negates as a product with -1, and its `*` takes no array: Intel COSY
// 10.2 (probes fx_conv_neg_re/ve/cm/da.fox) prints `start`, then stops at
// `B := -A` with `$$$ ERROR IN OPERATOR *, RIGHT ARGUMENT HAS WRONG TYPE:`
// for arrays of reals, vectors, complex numbers and DAs alike. Rosy's code
// didn't compile for CM, VE, DA or CD arrays.

#[test]
#[should_panic(expected = "ERROR IN OPERATOR *, RIGHT ARGUMENT HAS WRONG TYPE")]
fn neg_of_cm_array() {
    rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE A 100 2; VARIABLE B 100 2; A(1) := CM(1&2); A(2) := CM(3&-4); B := -A; WRITE 6 B(1); END;"
    );
}

#[test]
#[should_panic(expected = "ERROR IN OPERATOR *, RIGHT ARGUMENT HAS WRONG TYPE")]
fn neg_of_da_array_dynamic() {
    rosy_macros::rosy!(
        cosy,
        dynamic,
        "BEGIN; VARIABLE N 1; VARIABLE A 100 2; VARIABLE B 100 2; DAINI 2 1 0 N; A(1) := 2+DA(1); A(2) := 3*DA(1); B := -A; WRITE 6 B(1); END;"
    );
}

#[test]
#[should_panic(expected = "ERROR IN OPERATOR *, RIGHT ARGUMENT HAS WRONG TYPE")]
fn neg_of_typed_ve_array() {
    rosy_macros::rosy!(
        "BEGIN; VARIABLE (VE 2) A; VARIABLE (VE 2) B; A(1) := 1&2; A(2) := 3&4; B := -A; WRITE 6 B(1); END;"
    );
}

/// A rank-1 array of reals is not a vector: it stops too (Rosy negated it
/// element by element).
#[test]
#[should_panic(expected = "ERROR IN OPERATOR *, RIGHT ARGUMENT HAS WRONG TYPE")]
fn neg_of_typed_re_array() {
    rosy_macros::rosy!(
        "BEGIN; VARIABLE (RE 2) A; VARIABLE (RE 2) B; A(1) := 5; A(2) := 6; B := -A; WRITE 6 B(1); END;"
    );
}

/// The control: negating one element is a product with -1 (COSY: -1-2i,
/// -3+4i, and -(2+x) as a DA).
#[test]
fn neg_of_array_elements_runs() {
    let out = rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE A 100 2; VARIABLE B 100 2; A(1) := CM(1&2); A(2) := CM(3&-4); B(1) := -A(1); B(2) := -A(2); WRITE 6 B(1) B(2); END;"
    );
    assert_eq!(
        out.lines().collect::<Vec<_>>(),
        [
            " ( -1.00000000     , -2.00000000     )",
            " ( -3.00000000     ,  4.00000000     )"
        ]
    );
}
