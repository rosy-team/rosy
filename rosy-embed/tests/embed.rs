//! rosy-embed used as a user would: only this crate as a dependency (rosy-lib
//! is not in this test crate's extern prelude).

use rosy_embed::{CM, RosyValue, rosy};

#[test]
fn output_and_bindings() {
    let out = rosy!("BEGIN; VARIABLE (RE) X; X := 2; WRITE 6 X*3; END;");
    assert_eq!(out.trim(), "6.000000000000000");
    let (y, c): (f64, CM) = rosy!(in X = 2.0, out Y, inout C = CM::new(0.0, 1.0),
        "BEGIN; VARIABLE (RE) X; VARIABLE (RE) Y; VARIABLE (CM) C; Y := X*3; C := C*C; END;");
    assert_eq!((y, c), (6.0, CM::new(-1.0, 0.0)));
}

#[test]
fn procedures_and_dynamic() {
    let v: RosyValue = rosy!(cosy, dynamic, out Y,
        "BEGIN; VARIABLE Y 1; PROCEDURE SQ X; Y := X*X; ENDPROCEDURE; SQ 3; END;");
    assert_eq!(v.expect_re().unwrap(), 9.0);
}
