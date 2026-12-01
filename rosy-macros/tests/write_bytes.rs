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

// ---- CD, DA, CM and VE (rosy-team/rosy#123 finding 16, fmt2 fixes) -------
//
// Expected: Intel COSY 10.2, probe fx_fmt2_bytes2.fox (this program), the
// same bytes on unit 6 and in the file (checked with cmp and od -c): a zero
// CD is "   ALL COMPONENTS ZERO " and the 38-blank line every CD listing
// ends with; a zero DA keeps its dash line, both with a trailing blank; a
// CM part is right-justified in 17 columns; a vector line is two blanks
// and five G14.7E3 fields each followed by a blank, and the last line of a
// vector has one blank more.

const COSY_FMT2_BYTES: &str = "   ALL COMPONENTS ZERO \n                                      \n     I  COEFFICIENTS                           ORDER EXPONENTS\n     1  2.000000000000000      3.000000000000000       1   1 0\n                                      \n     ALL COMPONENTS ZERO \n     ------------------- \n (  1.00000000     ,-0.250000000     )\n (  0.00000000     ,              NaN)\n ( 0.100000000E+017,-0.150000000E+017)\n  -1.000000       2.000000       \n   1.000000      -2.000000       3.000000       4.000000       \n   1.000000       2.000000       3.000000       4.000000       5.000000       \n   1.000000       2.000000       3.000000       4.000000       5.000000      \n  -.6000000E+021  \n   1.000000       2.000000       3.000000       4.000000       5.000000      \n   6.000000       7.000000       8.000000       9.000000      -10.00000       \n";

/// The program is the probe's, on unit 6.
#[test]
fn write_fmt2_screen_bytes_are_cosys() {
    let typed = rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE NM 1; VARIABLE C 200; VARIABLE D 200; VARIABLE Z 100;
         VARIABLE Y 1; VARIABLE X 1; VARIABLE V2 3; VARIABLE V4 5; VARIABLE V5 6;
         VARIABLE V6 7; VARIABLE V10 11;
         DAINI 2 2 0 NM;
         C := CD(1) - CD(1); D := CM(2&3)*CD(1); Z := DA(1) - DA(1);
         Y := -1E-200*1E-200; X := SQRT(-1);
         V2 := -1&2; V4 := 1&-2&3&4; V5 := 1&2&3&4&5; V6 := 1&2&3&4&5&-6E20;
         V10 := 1&2&3&4&5&6&7&8&9&-10;
         WRITE 6 C D Z CM(1&-0.25) CM(Y&X) CM(1E16&-1.5E16) V2 V4 V5 V6 V10;
         END;"
    );
    assert_eq!(typed, COSY_FMT2_BYTES);
    let dynamic = rosy_macros::rosy!(
        cosy,
        dynamic,
        "BEGIN; VARIABLE NM 1; VARIABLE C 200; VARIABLE D 200; VARIABLE Z 100;
         VARIABLE Y 1; VARIABLE X 1; VARIABLE V2 3; VARIABLE V4 5; VARIABLE V5 6;
         VARIABLE V6 7; VARIABLE V10 11;
         DAINI 2 2 0 NM;
         C := CD(1) - CD(1); D := CM(2&3)*CD(1); Z := DA(1) - DA(1);
         Y := -1E-200*1E-200; X := SQRT(-1);
         V2 := -1&2; V4 := 1&-2&3&4; V5 := 1&2&3&4&5; V6 := 1&2&3&4&5&-6E20;
         V10 := 1&2&3&4&5&6&7&8&9&-10;
         WRITE 6 C D Z CM(1&-0.25) CM(Y&X) CM(1E16&-1.5E16) V2 V4 V5 V6 V10;
         END;"
    );
    assert_eq!(dynamic, COSY_FMT2_BYTES);
}

/// The same WRITE to a file unit.
#[test]
fn write_fmt2_file_bytes_are_cosys() {
    let out = rosy_macros::rosy!(
        cosy,
        "BEGIN; VARIABLE NM 1; VARIABLE C 200; VARIABLE D 200; VARIABLE Z 100;
         VARIABLE Y 1; VARIABLE X 1; VARIABLE V2 3; VARIABLE V4 5; VARIABLE V5 6;
         VARIABLE V6 7; VARIABLE V10 11;
         DAINI 2 2 0 NM;
         C := CD(1) - CD(1); D := CM(2&3)*CD(1); Z := DA(1) - DA(1);
         Y := -1E-200*1E-200; X := SQRT(-1);
         V2 := -1&2; V4 := 1&-2&3&4; V5 := 1&2&3&4&5; V6 := 1&2&3&4&5&-6E20;
         V10 := 1&2&3&4&5&6&7&8&9&-10;
         OPENF 23 'write_fmt2_typed.out' 'UNKNOWN';
         WRITE 23 C D Z CM(1&-0.25) CM(Y&X) CM(1E16&-1.5E16) V2 V4 V5 V6 V10;
         CLOSEF 23;
         END;"
    );
    assert_eq!(out, "");
    let path = std::path::Path::new("write_fmt2_typed.out");
    let file = std::fs::read_to_string(path).unwrap();
    let _ = std::fs::remove_file(path);
    assert_eq!(file, COSY_FMT2_BYTES);

    rosy_macros::rosy!(
        cosy,
        dynamic,
        "BEGIN; VARIABLE NM 1; VARIABLE C 200; VARIABLE D 200; VARIABLE Z 100;
         VARIABLE Y 1; VARIABLE X 1; VARIABLE V2 3; VARIABLE V4 5; VARIABLE V5 6;
         VARIABLE V6 7; VARIABLE V10 11;
         DAINI 2 2 0 NM;
         C := CD(1) - CD(1); D := CM(2&3)*CD(1); Z := DA(1) - DA(1);
         Y := -1E-200*1E-200; X := SQRT(-1);
         V2 := -1&2; V4 := 1&-2&3&4; V5 := 1&2&3&4&5; V6 := 1&2&3&4&5&-6E20;
         V10 := 1&2&3&4&5&6&7&8&9&-10;
         OPENF 23 'write_fmt2_dynamic.out' 'UNKNOWN';
         WRITE 23 C D Z CM(1&-0.25) CM(Y&X) CM(1E16&-1.5E16) V2 V4 V5 V6 V10;
         CLOSEF 23;
         END;"
    );
    let path = std::path::Path::new("write_fmt2_dynamic.out");
    let file = std::fs::read_to_string(path).unwrap();
    let _ = std::fs::remove_file(path);
    assert_eq!(file, COSY_FMT2_BYTES);
}
