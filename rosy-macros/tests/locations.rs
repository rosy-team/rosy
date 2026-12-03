//! Run-time failures say where in the Rosy source they happened.

use std::panic::catch_unwind;

/// `file:line:col: ` of the unique text `needle` in this file's Rosy
/// sources (lines that call `place_of` don't count).
fn place_of(needle: &str) -> String {
    let src = include_str!("locations.rs");
    let mut hits = src
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.contains("place_of("))
        .filter_map(|(n, l)| l.find(needle).map(|c| (n + 1, c + 1)));
    let (line, col) = hits.next().expect("needle in this file");
    assert!(hits.next().is_none(), "needle {needle:?} is not unique");
    format!("{}:{line}:{col}: ", file!())
}

fn failure(r: std::thread::Result<String>) -> String {
    let payload = r.expect_err("the program should fail");
    payload
        .downcast_ref::<String>()
        .cloned()
        .unwrap_or_default()
}

#[test]
fn inline_failure_points_into_the_rust_file() {
    let msg = failure(catch_unwind(|| {
        rosy_macros::rosy!(
            r#"
            BEGIN;
                VARIABLE (RE 3) A; VARIABLE (RE) I; I := 7;
                A(I) := 11;
            END;
            "#
        )
    }));
    let want = format!("Rosy program failed at {}", place_of("A(I) := 11;"));
    assert!(msg.starts_with(&want), "{msg}");
}

#[test]
fn failure_inside_a_procedure_names_its_line() {
    let msg = failure(catch_unwind(|| {
        rosy_macros::rosy!(
            r#"
            BEGIN;
                VARIABLE (RE 3) A;
                PROCEDURE SETAT K;
                    A(K) := 12;
                ENDPROCEDURE;
                SETAT 2; SETAT 9;
            END;
            "#
        )
    }));
    assert!(msg.contains(&place_of("A(K) := 12;")), "{msg}");
}

#[test]
fn a_returned_call_hands_the_location_back() {
    // SQ returns normally; the caller's statement then fails, and is blamed.
    let msg = failure(catch_unwind(|| {
        rosy_macros::rosy!(
            r#"
            BEGIN;
                VARIABLE (RE 3) A; VARIABLE (RE) Y;
                FUNCTION (RE) SQ X;
                    SQ := X*X;
                ENDFUNCTION;
                Y := 1;
                A(SQ(3)) := 13;
            END;
            "#
        )
    }));
    assert!(msg.contains(&place_of("A(SQ(3)) := 13;")), "{msg}");
}

#[test]
fn one_line_source_columns() {
    let msg = failure(catch_unwind(|| {
        rosy_macros::rosy!("BEGIN; VARIABLE (RE 2) A; A(5) := 14; END;")
    }));
    assert!(msg.contains(&place_of("A(5) := 14;")), "{msg}");
}

#[test]
fn quit_keeps_its_message_and_gains_a_place() {
    let msg = failure(catch_unwind(|| {
        rosy_macros::rosy!(cosy, "BEGIN; WRITE 6 'a'; QUIT 3; END;")
    }));
    assert!(msg.contains("QUIT 3"), "{msg}");
    assert!(msg.contains(&place_of("QUIT 3; END;")), "{msg}");
}
