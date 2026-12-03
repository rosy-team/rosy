//! Where unit 6 goes, and running a Rosy program inside another Rust program.
//!
//! A compiled Rosy program writes unit 6 to stdout. A program embedded with
//! `rosy!` / `include_rosy!` (crate `rosy-macros`) runs in-process through
//! [`run_captured`], which collects its unit-6 output into a `String`
//! instead, so tests can compare it.
//!
//! The runtime keeps process-wide state (RERAN's angle and generator, the
//! open files, DANOTW weights, the DAFSET filter, DAEPS, the working
//! directory). [`run_captured`] therefore runs one program at a time behind a
//! process-wide lock and resets that state before each run. Threads that run
//! programs wait their turn; that is correct but serial. A per-run context
//! would let them run in parallel (follow-up).

use std::cell::RefCell;
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;
use std::time::Instant;

thread_local! {
    /// Unit-6 output of the program running on this thread, when captured.
    static CAPTURE: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Start of the current in-process run, for CPUSEC/PWTIME.
static RUN_START: Mutex<Option<Instant>> = Mutex::new(None);

/// One in-process run at a time: the runtime's global state is shared.
static RUN_LOCK: Mutex<()> = Mutex::new(());

/// Write `s` to unit 6: the capture buffer of an in-process run on this
/// thread, otherwise stdout.
pub fn write_stdout(s: &str) {
    let captured = CAPTURE.with(|c| match c.borrow_mut().as_mut() {
        Some(buf) => {
            buf.push_str(s);
            true
        }
        None => false,
    });
    if !captured {
        let mut out = std::io::stdout().lock();
        out.write_all(s.as_bytes())
            .expect("failed writing to stdout");
    }
}

/// True while an in-process run captures this thread's unit-6 output.
pub fn capturing() -> bool {
    CAPTURE.with(|c| c.borrow().is_some())
}

/// `println!` for unit 6: goes through [`write_stdout`].
#[macro_export]
macro_rules! rosy_println {
    () => {
        $crate::output::write_stdout("\n")
    };
    ($($arg:tt)*) => {{
        let mut __rosy_line = ::std::format!($($arg)*);
        __rosy_line.push('\n');
        $crate::output::write_stdout(&__rosy_line);
    }};
}

/// `print!` for unit 6: goes through [`write_stdout`].
#[macro_export]
macro_rules! rosy_print {
    ($($arg:tt)*) => {
        $crate::output::write_stdout(&::std::format!($($arg)*))
    };
}

/// `OS cmd`: run `cmd` in the system shell and wait. A compiled program's
/// shell writes straight to its stdout; in an in-process run the shell's
/// stdout joins the captured unit-6 output. A failing command is ignored,
/// as in COSY.
pub fn run_shell(cmd: &str) {
    let mut command = if cfg!(windows) {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", cmd]);
        c
    } else {
        let mut c = std::process::Command::new("sh");
        c.args(["-c", cmd]);
        c
    };
    if capturing() {
        command.stderr(std::process::Stdio::inherit());
        if let Ok(out) = command.output() {
            write_stdout(&String::from_utf8_lossy(&out.stdout));
        }
    } else {
        let _ = std::io::stdout().flush();
        let _ = command.status();
    }
}

/// Unwind payload of `QUIT n` inside an in-process run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quit(pub i32);

/// `QUIT n`, after the caller flushed the files: close them, then end the
/// program. A compiled program exits the process (`QUIT 1` panics, for a
/// traceback); an in-process run unwinds back to [`run_captured`] instead.
pub fn rosy_quit(code: i32) -> ! {
    crate::core::file_io::rosy_close_all_files();
    if capturing() {
        std::panic::resume_unwind(Box::new(Quit(code)));
    }
    if code == 1 {
        panic!("QUIT with traceback requested");
    }
    std::process::exit(code)
}

/// Seconds since the current in-process run started (CPUSEC/PWTIME in
/// programs embedded with `rosy!`).
pub fn elapsed_seconds() -> f64 {
    let mut start = RUN_START.lock().unwrap_or_else(|p| p.into_inner());
    start
        .get_or_insert_with(Instant::now)
        .elapsed()
        .as_secs_f64()
}

/// An in-process run that failed: what it printed before, and why.
#[derive(Debug, Clone)]
pub struct RunError {
    pub stdout: String,
    pub message: String,
}

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)?;
        if !self.stdout.is_empty() {
            write!(f, "\n--- unit 6 before the failure ---\n{}", self.stdout)?;
        }
        Ok(())
    }
}

impl std::error::Error for RunError {}

/// Reset the runtime's process-wide state to what a fresh process has.
pub fn reset_process_state() {
    crate::core::file_io::rosy_close_all_files();
    crate::core::rng::reset();
    crate::taylor::reset_globals();
    // The DA runtime is per thread; a previous run on this thread left its own.
    crate::taylor::cleanup_taylor();
}

/// Run `program` in-process and return its unit-6 output.
///
/// Holds a process-wide lock for the whole run, resets global state first,
/// and runs in `dir` when given (file I/O is relative to it), restoring the
/// working directory afterwards. Files are flushed and closed at the end, as
/// at the end of a compiled program. `QUIT 0` ends the run normally; any
/// other QUIT, an error or a panic is a [`RunError`].
pub fn run_captured(
    dir: Option<&Path>,
    program: fn() -> anyhow::Result<()>,
) -> Result<String, RunError> {
    run_captured_with(dir, program).map(|(stdout, _)| stdout)
}

/// [`run_captured`] for a program that returns a value (the variables
/// `rosy!` binds with `out`): its unit-6 output, and the value, or `None`
/// when the program ended early with `QUIT 0`.
pub fn run_captured_with<T>(
    dir: Option<&Path>,
    program: impl FnOnce() -> anyhow::Result<T>,
) -> Result<(String, Option<T>), RunError> {
    let _guard = RUN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    reset_process_state();
    *RUN_START.lock().unwrap_or_else(|p| p.into_inner()) = Some(Instant::now());

    let old_dir = match dir {
        Some(d) => {
            let old = std::env::current_dir().ok();
            if let Err(e) = std::env::set_current_dir(d) {
                return Err(RunError {
                    stdout: String::new(),
                    message: format!("cannot enter {}: {e}", d.display()),
                });
            }
            old
        }
        None => None,
    };

    CAPTURE.with(|c| *c.borrow_mut() = Some(String::new()));
    // A program's state is its own locals, and `rosy!` moves its inputs in
    // by value and panics on any failure, so nothing half-updated survives
    // a panic. Another caller whose closure borrows state it keeps using
    // after a failed run must make that state unwind-safe itself.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(program));
    let flushed = crate::core::file_io::rosy_flush_all_files();
    crate::core::file_io::rosy_close_all_files();
    let stdout = CAPTURE.with(|c| c.borrow_mut().take()).unwrap_or_default();

    if let Some(old) = old_dir {
        let _ = std::env::set_current_dir(old);
    }

    let fail = |message: String, stdout: String| Err(RunError { stdout, message });
    match result {
        Ok(Ok(value)) => match flushed {
            Ok(()) => Ok((stdout, Some(value))),
            Err(e) => fail(format!("{e:#}"), stdout),
        },
        Ok(Err(e)) => fail(format!("{e:#}"), stdout),
        Err(payload) => {
            if let Some(Quit(code)) = payload.downcast_ref::<Quit>() {
                if *code == 0 {
                    return Ok((stdout, None));
                }
                return fail(format!("QUIT {code}"), stdout);
            }
            let msg = payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_else(|| "panic".into());
            fail(format!("panicked: {msg}"), stdout)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hello() -> anyhow::Result<()> {
        crate::rosy_println!("{}", 42);
        crate::rosy_print!("a");
        crate::rosy_println!();
        Ok(())
    }

    fn quits() -> anyhow::Result<()> {
        crate::rosy_println!("before");
        rosy_quit(0)
    }

    fn fails() -> anyhow::Result<()> {
        crate::rosy_println!("partial");
        anyhow::bail!("boom")
    }

    // run_captured closes every unit, so not alongside the file tests.
    #[serial_test::serial(file_units)]
    #[test]
    fn captures_unit_6() {
        assert_eq!(run_captured(None, hello).unwrap(), "42\na\n");
        assert!(!capturing());
    }

    // run_captured closes every unit, so not alongside the file tests.
    #[serial_test::serial(file_units)]
    #[test]
    fn quit_0_ends_the_run() {
        assert_eq!(run_captured(None, quits).unwrap(), "before\n");
    }

    // run_captured closes every unit, so not alongside the file tests.
    #[serial_test::serial(file_units)]
    #[test]
    fn errors_keep_partial_output() {
        let err = run_captured(None, fails).unwrap_err();
        assert_eq!(err.stdout, "partial\n");
        assert!(err.message.contains("boom"));
    }
}
