//! Process-wide compiler switches used by testing oracles.

use std::sync::atomic::{AtomicBool, Ordering};

static DYNAMIC_TYPES: AtomicBool = AtomicBool::new(false);

/// Type every slot (variables, arguments, function results) as `ANY`, so the
/// program takes the dynamic `RosyValue` path everywhere and no static type
/// guess is used. Its output must match the normally typed build; any
/// difference is a type-inference bug or a bug in one of the two paths.
pub fn set_dynamic_types(on: bool) {
    DYNAMIC_TYPES.store(on, Ordering::Relaxed);
}

/// True when `set_dynamic_types(true)` was called or `ROSY_DYNAMIC_TYPES` is
/// set to anything other than `0` or empty.
pub fn dynamic_types() -> bool {
    DYNAMIC_TYPES.load(Ordering::Relaxed)
        || std::env::var("ROSY_DYNAMIC_TYPES").is_ok_and(|v| !v.is_empty() && v != "0")
}
