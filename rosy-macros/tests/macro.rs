//! The macros themselves.

#[test]
fn rosy_returns_unit_6() {
    let out = rosy_macros::rosy!(
        r#"
        BEGIN;
            VARIABLE (RE) X;
            X := 2;
            WRITE 6 X*3;
            WRITE 6 'done';
        END;
        "#
    );
    assert_eq!(
        out.lines().map(str::trim).collect::<Vec<_>>(),
        ["6.000000000000000", "done"]
    );
}

#[test]
fn cosy_syntax_and_dynamic() {
    let typed = rosy_macros::rosy!(cosy, "BEGIN; VARIABLE X 1; X := 1.5; WRITE 6 X+1; END;");
    let dynamic = rosy_macros::rosy!(
        cosy,
        dynamic,
        "BEGIN; VARIABLE X 1; X := 1.5; WRITE 6 X+1; END;"
    );
    assert_eq!(typed.trim(), "2.500000000000000");
    assert_eq!(typed, dynamic);
}

#[test]
#[should_panic(expected = "QUIT 3")]
fn quit_nonzero_fails() {
    rosy_macros::rosy!(cosy, "BEGIN; WRITE 6 'a'; QUIT 3; END;");
}
