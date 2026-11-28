//! WRITE's exact bytes for reals and logicals, trailing blanks included,
//! on the screen and in a file (rosy-team/rosy#123 finding 16). The construct
//! harness ignores trailing blanks, so they are checked here.
//!
//! Expected: Intel COSY 10.2 (probes fx_misc_wre, fx_misc_wre2 on Metis, with
//! `od -c`): COSY writes a real as Fortran (1X,G23.16E3), 24 columns, and a
//! logical in 7 columns, the same bytes on unit 6 and on a file unit. Each
//! argument of one WRITE is its own line.

/// COSY's output for `WRITE u 1.5 -1.5 0 Z 0.5 -0.5 1E16 -1.5E16 1E-5 -1E-5
/// X 'A' 1.5 S LO(1) LO(0)` with Z = -0, X = NaN, S = 'ab'.
const COSY_BYTES: &str = "  1.500000000000000     \n -1.500000000000000     \n  0.000000000000000     \n  0.000000000000000     \n 0.5000000000000000     \n -.5000000000000000     \n 0.1000000000000000E+017\n -.1500000000000000E+017\n 0.1000000000000000E-004\n -.1000000000000000E-004\n                     NaN\nA\n  1.500000000000000     \nab\n TRUE  \n FALSE \n";

#[test]
fn write_screen_bytes_are_cosys() {
    let typed = rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE Z 1; VARIABLE X 1; VARIABLE S 80;
         Z := -1E-200*1E-200; X := SQRT(-1); S := 'ab';
         WRITE 6 1.5 -1.5 0 Z 0.5 -0.5 1E16 -1.5E16 1E-5 -1E-5 X 'A' 1.5 S LO(1) LO(0);
         END;"
    );
    assert_eq!(typed, COSY_BYTES);
    let dynamic = rosy_macros::rosy!(
        cosy,
        dynamic,
        "BEGIN; VARIABLE Z 1; VARIABLE X 1; VARIABLE S 80;
         Z := -1E-200*1E-200; X := SQRT(-1); S := 'ab';
         WRITE 6 1.5 -1.5 0 Z 0.5 -0.5 1E16 -1.5E16 1E-5 -1E-5 X 'A' 1.5 S LO(1) LO(0);
         END;"
    );
    assert_eq!(dynamic, COSY_BYTES);
}

/// The same WRITE to a file unit gives the same bytes in the file. The file
/// lands in this crate's folder (the test's working directory; `*.out` is
/// ignored by git) and is removed afterwards.
#[test]
fn write_file_bytes_are_cosys() {
    let path = std::path::Path::new("write_bytes_typed.out");
    let out = rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE Z 1; VARIABLE X 1; VARIABLE S 80;
         Z := -1E-200*1E-200; X := SQRT(-1); S := 'ab';
         OPENF 23 'write_bytes_typed.out' 'UNKNOWN';
         WRITE 23 1.5 -1.5 0 Z 0.5 -0.5 1E16 -1.5E16 1E-5 -1E-5 X 'A' 1.5 S LO(1) LO(0);
         CLOSEF 23;
         END;"
    );
    assert_eq!(out, "");
    let file = std::fs::read_to_string(path).unwrap();
    let _ = std::fs::remove_file(path);
    assert_eq!(file, COSY_BYTES);

    let path = std::path::Path::new("write_bytes_dynamic.out");
    rosy_macros::rosy!(
        cosy,
        dynamic,
        "BEGIN; VARIABLE Z 1; VARIABLE X 1; VARIABLE S 80;
         Z := -1E-200*1E-200; X := SQRT(-1); S := 'ab';
         OPENF 23 'write_bytes_dynamic.out' 'UNKNOWN';
         WRITE 23 1.5 -1.5 0 Z 0.5 -0.5 1E16 -1.5E16 1E-5 -1E-5 X 'A' 1.5 S LO(1) LO(0);
         CLOSEF 23;
         END;"
    );
    let file = std::fs::read_to_string(path).unwrap();
    let _ = std::fs::remove_file(path);
    assert_eq!(file, COSY_BYTES);
}
