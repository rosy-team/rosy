//! `in`, `out` and `inout`: top-level variables bound to Rust values.

use rosy_lib::{CM, RosyValue};

#[test]
fn in_and_out() {
    let (y, v): (f64, Vec<f64>) = rosy_macros::rosy!(
        in X = 2.0,
        out Y,
        out V,
        r#"
        BEGIN;
            VARIABLE (RE) X; VARIABLE (RE) Y; VARIABLE (VE) V;
            Y := X*3; V := X & Y;
        END;
        "#
    );
    assert_eq!((y, v), (6.0, vec![2.0, 6.0]));
}

#[test]
fn one_output_is_the_value_itself() {
    let y: f64 = rosy_macros::rosy!(out Y, "BEGIN; VARIABLE (RE) Y; Y := 4; END;");
    assert_eq!(y, 4.0);
}

#[test]
fn inputs_come_from_the_callers_scope() {
    let base = 10.0_f64;
    let scale = |k: f64| k * 2.0;
    // An integer converts with Into; a comma inside parentheses is fine.
    let y: f64 = rosy_macros::rosy!(
        in A = base,
        in B = scale(f64::max(1.0, 3.0)),
        in N = 2,
        out Y,
        "BEGIN; VARIABLE (RE) A; VARIABLE (RE) B; VARIABLE (RE) N; VARIABLE (RE) Y;
         Y := (A + B)*N; END;"
    );
    assert_eq!(y, 32.0);
}

#[test]
fn inout_and_other_types() {
    let (s, l, c): (String, bool, CM) = rosy_macros::rosy!(
        inout S = "abc".to_string(),
        inout L = false,
        inout C = CM::new(1.0, 2.0),
        r#"BEGIN; VARIABLE (ST) S; VARIABLE (LO) L; VARIABLE (CM) C;
           S := S & 'def'; L := TRUE; C := C*C; END;"#
    );
    assert_eq!(s, "abcdef");
    assert!(l);
    assert_eq!(c, CM::new(-3.0, 4.0));
}

#[test]
fn input_sets_a_later_declarations_size() {
    let a: Vec<f64> = rosy_macros::rosy!(
        in N = 4.0,
        out A,
        "BEGIN; VARIABLE (RE) N; VARIABLE (RE N) A; VARIABLE (RE) I;
         LOOP I 1 N; A(I) := I*I; ENDLOOP; END;"
    );
    assert_eq!(a, vec![1.0, 4.0, 9.0, 16.0]);
}

#[test]
fn procedures_update_bound_globals() {
    let total: f64 = rosy_macros::rosy!(
        in T = 1.0,
        out T2,
        "BEGIN; VARIABLE (RE) T; VARIABLE (RE) T2;
         PROCEDURE ADD X; T := T + X; ENDPROCEDURE;
         ADD 2; ADD 3; T2 := T; END;"
    );
    assert_eq!(total, 6.0);
}

#[test]
fn typed_output_matches_written_output() {
    // The typed value and the program's own WRITE agree.
    let text = rosy_macros::rosy!("BEGIN; VARIABLE (RE) Y; Y := SQRT(2)/3; WRITE 6 Y; END;");
    let y: f64 = rosy_macros::rosy!(out Y, "BEGIN; VARIABLE (RE) Y; Y := SQRT(2)/3; END;");
    assert_eq!(text.trim(), rosy_lib::RosyST::rosy_write_text(&y).trim());
    assert_eq!(y, 2f64.sqrt() / 3.0);
}

#[test]
fn dynamic_outputs_are_rosy_values() {
    let typed: f64 = rosy_macros::rosy!(in X = 1.5, out Y,
        "BEGIN; VARIABLE (RE) X; VARIABLE (RE) Y; Y := X + 1; END;");
    let dynamic: RosyValue = rosy_macros::rosy!(dynamic, in X = 1.5, out Y,
        "BEGIN; VARIABLE (RE) X; VARIABLE (RE) Y; Y := X + 1; END;");
    assert_eq!(dynamic.expect_re().unwrap(), typed);
}

#[test]
fn cosy_names_ignore_case() {
    let y: f64 = rosy_macros::rosy!(cosy, in x = 2.0, out y,
        "BEGIN; VARIABLE X 1; VARIABLE Y 1; Y := X*X; END;");
    assert_eq!(y, 4.0);
}

#[test]
#[should_panic(expected = "QUIT 0 before its outputs")]
fn quit_zero_before_outputs_panics() {
    let _: f64 = rosy_macros::rosy!(out Y, "BEGIN; VARIABLE (RE) Y; Y := 1; QUIT 0; END;");
}
