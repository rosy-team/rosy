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
