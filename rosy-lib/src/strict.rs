//! Strict mode: make lossy coercions fail loudly.
//!
//! Several runtime paths turn a value they cannot represent into something
//! smaller instead of failing: a vector read as its first entry, a DA read as
//! its constant part, an unparsable string read as 0, an index past the end
//! read as 0. In COSY these are errors or keep the full value, so each one can
//! turn a crash into a silently wrong number.
//!
//! With `ROSY_STRICT=1` in the environment of a compiled Rosy program, every
//! such site panics with a message naming what was dropped. Normal runs are
//! unchanged. This is a testing oracle: run a program or the construct suite
//! with it and every panic marks a place where information was thrown away.

use std::sync::OnceLock;

/// True when `ROSY_STRICT` is set to anything other than `0` or empty.
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("ROSY_STRICT").is_ok_and(|v| !v.is_empty() && v != "0"))
}

/// Report a lossy coercion: panics in strict mode, does nothing otherwise.
/// `what` is only evaluated in strict mode.
#[track_caller]
pub fn lossy(what: impl FnOnce() -> String) {
    if enabled() {
        panic!("ROSY_STRICT: lossy coercion: {}", what());
    }
}

/// An array element given to an intrinsic procedure as an output argument.
///
/// COSY hands a procedure a copy of an array element, so whatever the
/// procedure writes there is lost: `STCRE '5' Z(2)` leaves `Z(2)` as it was.
/// The generated code passes `&mut element_copy(Z(2), ...)`, a temporary the
/// procedure writes into and Rust drops afterwards. Strict mode reports the
/// discarded write, naming the procedure and the element as written.
#[track_caller]
pub fn element_copy<T>(value: T, procedure: &str, element: &str) -> T {
    lossy(|| {
        format!(
            "{procedure} writes into the array element {element}, which COSY \
             passes as a copy: the write is discarded and {element} keeps its value"
        )
    });
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn element_copy_returns_the_value_unchanged() {
        // The suite does not run with ROSY_STRICT set, so no report here.
        if !enabled() {
            assert_eq!(element_copy(12.5_f64, "STCRE", "Z(2)"), 12.5);
            assert_eq!(element_copy(String::from("A"), "SUBSTR", "S(I)"), "A");
        }
    }
}
