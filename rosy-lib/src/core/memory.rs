//! MEMALL / MEMFRE / MEMDPV / MEMWRT: COSY's views of its own memory pool.
//!
//! COSY keeps every variable in one pool of 8-byte words. `MEMALL` and
//! `MEMFRE` give the words in use and free there (Intel COSY 10.2: 100034 and
//! 199899966, summing to 2·10⁸), `MEMDPV unit X` dumps X's words to the unit
//! (a `** FOXDMP ** DUMP OF INA ...` block) and `MEMWRT unit` writes the whole
//! memory table. Rosy has no such pool (Rust allocates each value), so none of
//! these can give COSY's numbers. Programs call them for diagnostics only, so
//! they are not errors; instead each says plainly that it is unsupported
//! (rosy-team/rosy#123 finding 25):
//!
//! - `MEMALL` returns 0 and `MEMFRE` returns [`MEMFRE_UNSUPPORTED`]
//!   (`isize::MAX`, 9.2E18), so a program's "is there room?" test
//!   (`IF FREE > NEEDED`) passes, and neither looks like a real measurement.
//!   The first call prints a one-time warning to stderr.
//! - `MEMDPV` and `MEMWRT` write one line to their unit saying they are
//!   unsupported in Rosy, where a reader of that unit expects the dump.

use std::sync::Once;

use anyhow::Result;

/// What `MEMFRE` returns: `isize::MAX` words, far more than any real pool,
/// so a free-memory check passes and the number can't pass for a reading.
pub const MEMFRE_UNSUPPORTED: f64 = isize::MAX as f64;

static MEM_WARNING: Once = Once::new();

/// The warning the first `MEMALL` or `MEMFRE` prints to stderr.
pub const MEM_WARNING_TEXT: &str = "Rosy: MEMALL and MEMFRE are not supported (Rosy has no \
     COSY memory pool); MEMALL gives 0 and MEMFRE gives 9.2E18, so free-memory checks pass.";

/// How often MEMALL/MEMFRE asked for the warning (tests only: the warning
/// itself is printed once per process, so this shows each call asks).
#[cfg(test)]
static WARN_REQUESTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn warn_once() {
    #[cfg(test)]
    WARN_REQUESTS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    MEM_WARNING.call_once(|| eprintln!("{MEM_WARNING_TEXT}"));
}

/// `MEMALL`: words in use in COSY's pool. Rosy has none: always 0.
pub fn rosy_memall() -> f64 {
    warn_once();
    0.0
}

/// `MEMFRE`: free words in COSY's pool. Rosy has none: always
/// [`MEMFRE_UNSUPPORTED`], so a check for room passes.
pub fn rosy_memfre() -> f64 {
    warn_once();
    MEMFRE_UNSUPPORTED
}

/// The line `MEMDPV` / `MEMWRT` write to their unit in place of COSY's dump.
pub fn mem_unsupported_line(procedure: &str) -> String {
    format!("{procedure} is not supported in Rosy (no COSY memory pool to dump)")
}

/// `MEMDPV unit X` / `MEMWRT unit`: write [`mem_unsupported_line`] to the
/// unit as `WRITE` would: unit 6 is the screen, any other unit must have a
/// file open (an error otherwise, as for `WRITE`).
pub fn rosy_mem_unsupported(unit: impl crate::AsF64, procedure: &str) -> Result<()> {
    let unit = crate::rosy_as_u64(&unit);
    let line = mem_unsupported_line(procedure);
    if unit == 6 {
        crate::output::write_stdout(&format!("{line}\n"));
        Ok(())
    } else {
        crate::core::file_io::rosy_write_to_unit(unit as f64, line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memall_and_memfre_are_fixed_and_unmistakable() {
        // Two calls each: the values never depend on the process's memory.
        for _ in 0..2 {
            assert_eq!(rosy_memall(), 0.0);
            assert_eq!(rosy_memfre(), 9223372036854775807.0);
        }
        // A program's "is there room for N words?" test passes for any
        // realistic N, up to COSY's whole 2E8-word pool and far beyond.
        assert!(rosy_memfre() > 1e18);
        assert!(MEM_WARNING.is_completed(), "the stderr warning was printed");
        // Each of MEMALL and MEMFRE goes through the warning, so whichever a
        // program calls first prints it (no other test calls them).
        use std::sync::atomic::Ordering::SeqCst;
        let before = WARN_REQUESTS.load(SeqCst);
        rosy_memall();
        assert_eq!(WARN_REQUESTS.load(SeqCst), before + 1, "MEMALL warns");
        rosy_memfre();
        assert_eq!(WARN_REQUESTS.load(SeqCst), before + 2, "MEMFRE warns");
        assert!(MEM_WARNING_TEXT.contains("MEMALL and MEMFRE are not supported"));
    }

    #[test]
    fn unsupported_line_names_the_procedure() {
        assert_eq!(
            mem_unsupported_line("MEMDPV"),
            "MEMDPV is not supported in Rosy (no COSY memory pool to dump)"
        );
        assert_eq!(
            mem_unsupported_line("MEMWRT"),
            "MEMWRT is not supported in Rosy (no COSY memory pool to dump)"
        );
    }

    // The unit registry is shared by the whole process (see file_io's tests).
    #[serial_test::serial(file_units)]
    #[test]
    fn memdpv_and_memwrt_write_their_note_to_a_file_unit() {
        use crate::core::file_io::{rosy_closef, rosy_openf};
        let path = std::env::temp_dir().join(format!("rosy-{}-memnote.txt", std::process::id()));
        let p = path.to_str().unwrap().to_string();
        let _ = std::fs::remove_file(&path);
        rosy_openf(193.0, &p, "unknown").unwrap();
        rosy_mem_unsupported(193.0, "MEMDPV").unwrap();
        rosy_mem_unsupported(193.0, "MEMWRT").unwrap();
        rosy_closef(193.0).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "MEMDPV is not supported in Rosy (no COSY memory pool to dump)\n\
             MEMWRT is not supported in Rosy (no COSY memory pool to dump)\n"
        );
        let _ = std::fs::remove_file(&path);
        // Nothing went to the screen, and a unit with no file is an error.
        assert!(rosy_mem_unsupported(194.0, "MEMWRT").is_err());
    }

    fn memdpv_on_6() -> anyhow::Result<()> {
        rosy_mem_unsupported(6.0, "MEMDPV")?;
        rosy_mem_unsupported(6.4, "MEMWRT")
    }

    #[serial_test::serial(file_units)]
    #[test]
    fn memdpv_on_unit_6_goes_to_the_screen() {
        let out = crate::output::run_captured(None, memdpv_on_6).unwrap();
        assert_eq!(
            out,
            "MEMDPV is not supported in Rosy (no COSY memory pool to dump)\n\
             MEMWRT is not supported in Rosy (no COSY memory pool to dump)\n"
        );
    }
}
