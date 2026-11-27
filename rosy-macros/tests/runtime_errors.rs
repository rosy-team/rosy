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
