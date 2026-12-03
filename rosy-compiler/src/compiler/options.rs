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

thread_local! {
    // Per thread: a transpile runs on its caller's thread, and transpiles on
    // other threads (parallel tests, a language server) mustn't see it.
    static SOURCE_LOCATIONS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Emit run-time source locations: each statement records where it is
/// (`rosy_lib::output::at`) before it runs, and each PROCEDURE and FUNCTION
/// puts its caller's location back when it returns normally, so a failure
/// reports the Rosy line it happened on. Off by default (the CLI and the
/// language server leave it off, so their output is unchanged); `rosy!`
/// turns it on through `TranspileOptions::source_locations`.
pub fn set_source_locations(on: bool) {
    SOURCE_LOCATIONS.with(|s| s.set(on));
}

pub fn source_locations() -> bool {
    SOURCE_LOCATIONS.with(|s| s.get())
}

/// The file name `api::transpile_source` gives COSY source that has no file.
/// A location in it is reported without a file, as for Rosy source without
/// one, so the embedder can place it.
pub const INLINE_SOURCE_NAME: &str = "rosy-source.fox";

/// The statement that records `loc` as the current location, when source
/// locations are on.
pub fn location_marker(loc: &crate::program::statements::SourceLocation) -> Option<String> {
    if !source_locations() {
        return None;
    }
    let file = match &loc.file {
        Some(path) if path != std::path::Path::new(INLINE_SOURCE_NAME) => {
            format!("Some({:?})", path.to_string_lossy())
        }
        _ => "None".to_string(),
    };
    Some(format!(
        "rosy_lib::output::at(&rosy_lib::output::Loc {{ file: {file}, line: {}, col: {} }});",
        loc.line, loc.col
    ))
}

/// A PROCEDURE or FUNCTION body's statements, with the caller's location
/// saved first and put back last when source locations are on (an error or
/// panic inside skips the restore, so it keeps its own location). Unchanged
/// otherwise.
pub fn with_call_locations(statements: &[String]) -> Vec<String> {
    if !source_locations() {
        return statements.to_vec();
    }
    let mut out = Vec::with_capacity(statements.len() + 2);
    out.push("let __rosy_caller_loc = rosy_lib::output::current_location();".to_string());
    out.extend(statements.iter().cloned());
    out.push("rosy_lib::output::restore_location(__rosy_caller_loc);".to_string());
    out
}
