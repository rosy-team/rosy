//! COSY vs Rosy syntax for the current file (`.fox` vs `.rosy`).
//!
//! Thread-local so INCLUDE / LSP can switch per path. Not a process singleton.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

thread_local! {
    static COSY_SYNTAX: Cell<bool> = const { Cell::new(false) };
    static CURRENT_PATH: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    /// Variable names declared so far while building the AST, one list per
    /// open PROCEDURE/FUNCTION (outermost first).
    static DECLARED_NAMES: RefCell<Vec<Vec<String>>> = const { RefCell::new(Vec::new()) };
}

// ── Declared names, for `NAME(args)` with NAME an intrinsic ─────────────────
//
// COSY lets a declared variable shadow an intrinsic function: with
// `VARIABLE RE 1 3` in scope, `RE(2)` is an element, not the conversion
// (rosy-team/rosy#123 finding 46; COSY's own cosy.fox relies on it). The
// grammar cannot know, so the AST builder records each VARIABLE and
// procedure/function argument in source order (COSY declares before use)
// and `NAME(args)` becomes an indexed variable when NAME is visible here.

/// Forget all declared names (start of a top-level program).
pub fn reset_declared_names() {
    DECLARED_NAMES.with(|d| *d.borrow_mut() = vec![Vec::new()]);
}

/// Record a declared variable or argument in the innermost open scope.
pub fn declare_name(name: &str) {
    DECLARED_NAMES.with(|d| {
        let mut d = d.borrow_mut();
        if d.is_empty() {
            d.push(Vec::new());
        }
        d.last_mut().expect("scope").push(name.to_string());
    });
}

/// Whether a variable of this name is visible (COSY syntax ignores case).
pub fn is_declared_name(name: &str) -> bool {
    let cosy = is_cosy_syntax();
    DECLARED_NAMES.with(|d| {
        d.borrow().iter().flatten().any(|n| {
            if cosy {
                n.eq_ignore_ascii_case(name)
            } else {
                n == name
            }
        })
    })
}

/// A PROCEDURE/FUNCTION body: names declared inside vanish when it drops.
#[must_use]
pub struct NameScope(());

pub fn enter_name_scope() -> NameScope {
    DECLARED_NAMES.with(|d| d.borrow_mut().push(Vec::new()));
    NameScope(())
}

impl Drop for NameScope {
    fn drop(&mut self) {
        DECLARED_NAMES.with(|d| {
            d.borrow_mut().pop();
        });
    }
}

pub fn set_cosy_syntax(enabled: bool) {
    COSY_SYNTAX.with(|c| c.set(enabled));
}

pub fn is_cosy_syntax() -> bool {
    COSY_SYNTAX.with(Cell::get)
}

pub fn current_source_path() -> Option<PathBuf> {
    CURRENT_PATH.with(|c| c.borrow().clone())
}

pub fn is_fox_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("fox"))
}

/// Set syntax from `path` (`.fox` → COSY). Missing path stays Rosy.
pub fn apply_from_path(path: Option<&Path>) {
    set_cosy_syntax(path.is_some_and(is_fox_path));
}

/// Run `f` with syntax and source path for `path`, then restore both.
pub fn with_path<T>(path: Option<&Path>, f: impl FnOnce() -> T) -> T {
    let prev_syntax = is_cosy_syntax();
    let prev_path = current_source_path();
    apply_from_path(path);
    CURRENT_PATH.with(|c| *c.borrow_mut() = path.map(Path::to_path_buf));
    let out = f();
    set_cosy_syntax(prev_syntax);
    CURRENT_PATH.with(|c| *c.borrow_mut() = prev_path);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn declared_names_follow_scopes() {
        reset_declared_names();
        declare_name("RE");
        {
            let _scope = enter_name_scope();
            declare_name("Sin");
            assert!(is_declared_name("RE") && is_declared_name("Sin"));
            assert!(!is_declared_name("SIN"), "Rosy syntax keeps case");
            with_path(Some(Path::new("/tmp/x.fox")), || {
                assert!(is_declared_name("sin"), "COSY syntax ignores case");
            });
        }
        assert!(is_declared_name("RE"));
        assert!(!is_declared_name("Sin"), "gone after the procedure");
        reset_declared_names();
        assert!(!is_declared_name("RE"));
    }

    #[test]
    fn with_path_sets_and_restores() {
        assert!(current_source_path().is_none());
        with_path(Some(Path::new("/tmp/foo.rosy")), || {
            assert_eq!(
                current_source_path().as_deref(),
                Some(Path::new("/tmp/foo.rosy"))
            );
            with_path(Some(Path::new("/tmp/bar.fox")), || {
                assert!(is_cosy_syntax());
                assert_eq!(
                    current_source_path().as_deref(),
                    Some(Path::new("/tmp/bar.fox"))
                );
            });
            assert!(!is_cosy_syntax());
            assert_eq!(
                current_source_path().as_deref(),
                Some(Path::new("/tmp/foo.rosy"))
            );
        });
        assert!(current_source_path().is_none());
    }
}
