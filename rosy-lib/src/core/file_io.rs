//! File I/O runtime support for Rosy.
//!
//! Provides a file handle registry that maps COSY-style unit numbers
//! to Rust file handles. Supports both ASCII and binary I/O modes.

use anyhow::{Context, Result, bail};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::Mutex;

/// Global file handle registry, mapping unit numbers to open file handles.
static FILE_REGISTRY: Mutex<Option<HashMap<u64, FileHandle>>> = Mutex::new(None);

/// Bytes a file's writer holds before it writes them out, and bytes read
/// ahead at a time.
///
/// Writes are buffered, as Fortran's are: one line is not one system call.
/// A file's data reaches it when it is closed, before anything reads or
/// repositions that unit, whenever any file is opened (another unit may read
/// it), and at every point where another process or program could look at
/// it: PLOOP entry and exit, OS, QUIT and program exit (see
/// [`rosy_flush_all_files`]).
const WRITE_BUFFER: usize = 1 << 16;
const READ_BUFFER: usize = 1 << 16;

/// Write out every open file's buffered data.
pub fn rosy_flush_all_files() -> Result<()> {
    let mut reg = FILE_REGISTRY.lock().unwrap();
    if let Some(registry) = reg.as_mut() {
        for (unit, handle) in registry.iter_mut() {
            handle
                .flush()
                .with_context(|| format!("Failed to flush file on unit {}", unit))?;
        }
    }
    Ok(())
}

/// An open unit: a Fortran sequential file.
///
/// One descriptor serves both reads and writes, with the unit's logical
/// position (the record boundary the program is at) tracked here, not taken
/// from the descriptor: read-ahead and buffered writes both move the
/// descriptor away from it.  The logical position is
/// `os_pos - unread read-ahead + pending writes`.
///
/// Fortran's rule for a sequential file: a WRITE makes its record the last
/// one in the file.  A write after REWF, BACKF or a READ replaces everything
/// after the current position, so the file is cut there before the first
/// write that follows any positioning; a REWF or BACKF after writing, or
/// closing the unit, keeps every record written.
struct FileHandle {
    file: File,
    _path: String,
    is_binary: bool,
    can_read: bool,
    can_write: bool,
    /// 'APPEND' (not in COSY): every write goes to the end of the file, so
    /// ranks can write the parts of one file in turn.  Nothing is cut.
    append: bool,
    /// Where the descriptor is.
    os_pos: u64,
    /// Read-ahead; `rbuf[rpos..]` is not yet consumed and ends at `os_pos`.
    rbuf: Vec<u8>,
    rpos: usize,
    /// Written data not yet out; it starts at `os_pos`.  Empty whenever
    /// `rbuf` holds unread data.
    wbuf: Vec<u8>,
    /// The last transfer was a write: the file already ends at the end of
    /// the last record written, so later writes just continue.
    writing: bool,
    /// A READ found the end of the file.  Fortran is then past the end-of-file
    /// mark, and one BACKF steps back over that mark only.
    past_end: bool,
    /// A 'SCRATCH' unit's temporary file, removed when the unit closes
    /// (already removed right after opening where the system allows it).
    scratch: Option<std::path::PathBuf>,
}

impl FileHandle {
    fn new(file: File, path: &str, is_binary: bool, can_read: bool, can_write: bool) -> Self {
        Self {
            file,
            _path: path.to_string(),
            is_binary,
            can_read,
            can_write,
            append: false,
            os_pos: 0,
            rbuf: Vec::new(),
            rpos: 0,
            wbuf: Vec::new(),
            writing: false,
            past_end: false,
            scratch: None,
        }
    }

    fn logical_pos(&self) -> u64 {
        self.os_pos - (self.rbuf.len() - self.rpos) as u64 + self.wbuf.len() as u64
    }

    /// Write out pending data.
    fn flush(&mut self) -> std::io::Result<()> {
        if !self.wbuf.is_empty() {
            self.file.write_all(&self.wbuf)?;
            self.os_pos = if self.append {
                self.file.stream_position()?
            } else {
                self.os_pos + self.wbuf.len() as u64
            };
            self.wbuf.clear();
        }
        Ok(())
    }

    /// Put the descriptor at `pos`, dropping read-ahead and writing out
    /// pending data first.
    fn seek_to(&mut self, pos: u64) -> std::io::Result<()> {
        self.flush()?;
        self.file.seek(SeekFrom::Start(pos))?;
        self.os_pos = pos;
        self.rbuf.clear();
        self.rpos = 0;
        Ok(())
    }

    /// REWF.
    fn rewind(&mut self) -> std::io::Result<()> {
        self.seek_to(0)?;
        self.writing = false;
        self.past_end = false;
        Ok(())
    }

    fn write_bytes(&mut self, unit: u64, bytes: &[u8]) -> Result<()> {
        if !self.can_write {
            bail!(
                "File on unit {} is not open for writing (a read-only file?)",
                unit
            );
        }
        if !self.writing {
            // First write since the unit was opened or positioned: the file
            // ends here from now on.
            let pos = self.logical_pos();
            self.seek_to(pos)
                .with_context(|| format!("Failed to position file on unit {}", unit))?;
            if !self.append {
                self.file
                    .set_len(pos)
                    .with_context(|| format!("Failed to cut file on unit {}", unit))?;
            }
            self.writing = true;
            self.past_end = false;
        }
        self.wbuf.extend_from_slice(bytes);
        if self.wbuf.len() >= WRITE_BUFFER {
            self.flush()
                .with_context(|| format!("Failed to write to file on unit {}", unit))?;
        }
        Ok(())
    }

    /// Get ready to read: pending writes go out first.
    fn begin_read(&mut self, unit: u64) -> Result<()> {
        if !self.can_read {
            bail!(
                "File on unit {} is not open for reading (opened as 'append')",
                unit
            );
        }
        self.flush()
            .with_context(|| format!("Failed to flush file on unit {} before reading it", unit))?;
        self.writing = false;
        Ok(())
    }

    /// Make read-ahead available; false at the end of the file.
    fn fill(&mut self) -> std::io::Result<bool> {
        if self.rpos < self.rbuf.len() {
            return Ok(true);
        }
        self.rbuf.resize(READ_BUFFER, 0);
        self.rpos = 0;
        let n = loop {
            match self.file.read(&mut self.rbuf) {
                Ok(n) => break n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    self.rbuf.clear();
                    return Err(e);
                }
            }
        };
        self.rbuf.truncate(n);
        self.os_pos += n as u64;
        Ok(n > 0)
    }

    /// One text record without its line end, or `None` at the end of the
    /// file.  A last line without a newline is still a record.
    fn read_line(&mut self, unit: u64) -> Result<Option<Vec<u8>>> {
        self.begin_read(unit)?;
        let mut line = Vec::new();
        loop {
            if !self
                .fill()
                .with_context(|| format!("Failed to read from file on unit {}", unit))?
            {
                if line.is_empty() {
                    self.past_end = true;
                    return Ok(None);
                }
                break;
            }
            let avail = &self.rbuf[self.rpos..];
            if let Some(i) = avail.iter().position(|&b| b == b'\n') {
                line.extend_from_slice(&avail[..i]);
                self.rpos += i + 1;
                break;
            }
            line.extend_from_slice(avail);
            self.rpos = self.rbuf.len();
        }
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        Ok(Some(line))
    }

    /// Exactly `n` bytes; `None` if the file ends first (then nothing is
    /// consumed).
    fn read_exact_bytes(&mut self, unit: u64, n: usize) -> Result<Option<Vec<u8>>> {
        self.begin_read(unit)?;
        let start = self.logical_pos();
        let mut out = Vec::with_capacity(n);
        while out.len() < n {
            if !self
                .fill()
                .with_context(|| format!("Failed to read from file on unit {}", unit))?
            {
                self.seek_to(start)
                    .with_context(|| format!("Failed to position file on unit {}", unit))?;
                self.past_end = true;
                return Ok(None);
            }
            let take = (n - out.len()).min(self.rbuf.len() - self.rpos);
            out.extend_from_slice(&self.rbuf[self.rpos..self.rpos + take]);
            self.rpos += take;
        }
        Ok(Some(out))
    }

    /// `len` bytes of the file at `at`, read directly (the caller
    /// repositions afterwards).
    fn read_at(&mut self, at: u64, len: usize) -> std::io::Result<Vec<u8>> {
        self.file.seek(SeekFrom::Start(at))?;
        let mut buf = vec![0u8; len];
        self.file.read_exact(&mut buf)?;
        Ok(buf)
    }

    /// BACKF: step back one record.  After a write, the records written stay
    /// (the file was cut before the first of them); after a READ that found
    /// the end of the file, this steps back over the end-of-file mark only.
    /// At the first record it does nothing.
    fn backspace(&mut self, unit: u64) -> Result<()> {
        let pos = self.logical_pos();
        self.seek_to(pos)
            .with_context(|| format!("Failed to position file on unit {}", unit))?;
        self.writing = false;
        if self.past_end {
            self.past_end = false;
            return Ok(());
        }
        if pos == 0 {
            return Ok(());
        }
        let start = if self.is_binary {
            // A Fortran unformatted record: length, data, length.  This steps
            // back one such record, as COSY does; a COSY value is several of
            // them (finding 22), so a READB after BACKF meets the middle of a
            // value and fails, in COSY too.
            if pos < 8 {
                0
            } else {
                let tail = self
                    .read_at(pos - 4, 4)
                    .with_context(|| format!("Failed to read record length on unit {}", unit))?;
                let len = u32::from_le_bytes(tail.try_into().unwrap()) as u64;
                pos.saturating_sub(len + 8)
            }
        } else {
            // A text record ends with '\n'; skip the one ending the record
            // just before `pos`, then find the one before that.
            let mut end = pos;
            if self
                .read_at(pos - 1, 1)
                .with_context(|| format!("Failed to read file on unit {}", unit))?[0]
                == b'\n'
            {
                end -= 1;
            }
            let mut start = 0;
            const CHUNK: u64 = 4096;
            while end > 0 {
                let from = end.saturating_sub(CHUNK);
                let chunk = self
                    .read_at(from, (end - from) as usize)
                    .with_context(|| format!("Failed to read file on unit {}", unit))?;
                if let Some(i) = chunk.iter().rposition(|&b| b == b'\n') {
                    start = from + i as u64 + 1;
                    break;
                }
                end = from;
            }
            start
        };
        self.seek_to(start)
            .with_context(|| format!("Failed to step back on unit {}", unit))?;
        Ok(())
    }
}

impl Drop for FileHandle {
    /// Closing a unit (CLOSEF, reopening it, or the end of the program)
    /// writes out what is still buffered.  The file already ends at the last
    /// record written (see `write_bytes`).
    fn drop(&mut self) {
        let _ = self.flush();
        if let Some(path) = self.scratch.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// A new, empty temporary file for a 'SCRATCH' unit.  On Unix its name is
/// removed at once (the open descriptor keeps the data); elsewhere the path
/// is returned so the unit removes it at close.
fn scratch_file(dir: &std::path::Path) -> std::io::Result<(File, Option<std::path::PathBuf>)> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    loop {
        let path = dir.join(format!(
            "rosy-scratch-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => {
                if cfg!(unix) && std::fs::remove_file(&path).is_ok() {
                    return Ok((file, None));
                }
                return Ok((file, Some(path)));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

/// Close every open unit, as the end of a COSY program does: written files
/// are flushed and end at the last record written (see `FileHandle`).
/// Called when the program finishes and before `QUIT`; the registry is a
/// static, so without this its handles would never be dropped.
pub fn rosy_close_all_files() {
    if let Ok(mut reg) = FILE_REGISTRY.lock() {
        if let Some(registry) = reg.as_mut() {
            registry.clear();
        }
    }
}

fn ensure_registry() {
    let mut reg = FILE_REGISTRY.lock().unwrap();
    if reg.is_none() {
        *reg = Some(HashMap::new());
    }
}

/// Run `f` on the handle of `unit`, or fail if nothing is open there.
fn with_unit<T>(
    unit: u64,
    opener: &str,
    f: impl FnOnce(&mut FileHandle) -> Result<T>,
) -> Result<T> {
    ensure_registry();
    let mut reg = FILE_REGISTRY.lock().unwrap();
    let registry = reg.as_mut().unwrap();
    let handle = registry.get_mut(&unit).with_context(|| {
        format!(
            "No file open on unit {}. Use {} to open a file first.",
            unit, opener
        )
    })?;
    f(handle)
}

/// Run `f` on the handle of `unit` if one is open; COSY ignores REWF, BACKF
/// and CLOSEF on a unit that isn't.
fn with_unit_if_open(unit: u64, f: impl FnOnce(&mut FileHandle) -> Result<()>) -> Result<()> {
    ensure_registry();
    let mut reg = FILE_REGISTRY.lock().unwrap();
    let registry = reg.as_mut().unwrap();
    match registry.get_mut(&unit) {
        Some(handle) => f(handle),
        None => Ok(()),
    }
}

/// Open a file for ASCII I/O (OPENF).
///
/// Arguments follow COSY/Fortran conventions:
/// - `unit`: unit number (integer)
/// - `filename`: path to the file
/// - `status`: Fortran-style status, any case, blanks around it ignored.
///   As in COSY, every unit can be read and written whatever its status
///   (a file without write permission opened 'OLD' is read-only); the
///   status only says what must exist and what happens to it at open:
///   - `'unknown'`: open the file as it is, or create it empty
///   - `'old'`: the file must exist
///   - `'new'`: the file must not exist; it is created
///   - `'replace'`: create the file, or empty an existing one
///   - `'scratch'`: a nameless temporary file, gone when the unit is
///     closed; the name is ignored and the named file left alone (COSY)
///   - `'append'`: open for writing at the end, creating the file if needed
///     (Fortran's `POSITION='APPEND'`; not in COSY). Lets ranks write the
///     parts of one file in turn.
pub fn rosy_openf(
    unit: impl crate::IntoF64,
    filename: impl crate::RecstFmt,
    status: impl crate::RecstFmt,
) -> Result<()> {
    open_file_impl(
        unit.into_f64(),
        &filename.recst_fmt(),
        &status.recst_fmt(),
        false,
    )
}

/// Open a file for binary I/O (OPENFB).
pub fn rosy_openfb(
    unit: impl crate::IntoF64,
    filename: impl crate::RecstFmt,
    status: impl crate::RecstFmt,
) -> Result<()> {
    open_file_impl(
        unit.into_f64(),
        &filename.recst_fmt(),
        &status.recst_fmt(),
        true,
    )
}

fn open_file_impl(unit: f64, filename: &str, status: &str, is_binary: bool) -> Result<()> {
    ensure_registry();
    let unit_num = unit as u64;
    let status_lower = status.trim().to_lowercase();

    let mut reg = FILE_REGISTRY.lock().unwrap();
    let registry = reg.as_mut().unwrap();

    // Another unit may be about to read what an open one has written.
    for (unit, handle) in registry.iter_mut() {
        handle
            .flush()
            .with_context(|| format!("Failed to flush file on unit {}", unit))?;
    }

    // Close any existing file on this unit
    if registry.contains_key(&unit_num) {
        registry.remove(&unit_num);
    }

    let read_write = || {
        let mut o = OpenOptions::new();
        o.read(true).write(true);
        o
    };
    let handle = match status_lower.as_str() {
        "unknown" => {
            // Existing file contents are kept until the first write; a new
            // file is created empty if needed.
            let file = read_write().create(true).open(filename).with_context(|| {
                format!("Failed to open file '{}' (unit {})", filename, unit_num)
            })?;
            FileHandle::new(file, filename, is_binary, true, true)
        }
        "append" => {
            let file = OpenOptions::new()
                .append(true)
                .create(true)
                .open(filename)
                .with_context(|| {
                    format!(
                        "Failed to open file '{}' for appending (unit {})",
                        filename, unit_num
                    )
                })?;
            let mut h = FileHandle::new(file, filename, is_binary, false, true);
            h.append = true;
            h.os_pos = h.file.seek(SeekFrom::End(0)).with_context(|| {
                format!(
                    "Failed to open file '{}' for appending (unit {})",
                    filename, unit_num
                )
            })?;
            h
        }
        "replace" => {
            let file = read_write()
                .create(true)
                .truncate(true)
                .open(filename)
                .with_context(|| {
                    format!(
                        "Failed to open file '{}' for writing (unit {})",
                        filename, unit_num
                    )
                })?;
            FileHandle::new(file, filename, is_binary, true, true)
        }
        "old" => {
            // COSY can write to an 'OLD' unit too. A file we may only read
            // still opens, read-only.
            let opened = match read_write().open(filename) {
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                    File::open(filename).map(|f| (f, false))
                }
                other => other.map(|f| (f, true)),
            };
            let (file, can_write) = opened.with_context(|| {
                format!(
                    "Failed to open existing file '{}' (unit {}): file not found?",
                    filename, unit_num
                )
            })?;
            FileHandle::new(file, filename, is_binary, true, can_write)
        }
        "new" => {
            let file = read_write()
                .create_new(true)
                .open(filename)
                .with_context(|| {
                    format!(
                        "Failed to create new file '{}' (unit {}). File may already exist.",
                        filename, unit_num
                    )
                })?;
            FileHandle::new(file, filename, is_binary, true, true)
        }
        "scratch" => {
            let (file, path) = scratch_file(&std::env::temp_dir())
                .with_context(|| format!("Failed to create a scratch file (unit {})", unit_num))?;
            let mut h = FileHandle::new(file, filename, is_binary, true, true);
            h.scratch = path;
            h
        }
        _ => bail!(
            "Unknown file status '{}' for OPENF/OPENFB. Expected 'unknown', 'old', 'new', 'replace', 'scratch', or 'append'.",
            status
        ),
    };
    registry.insert(unit_num, handle);

    Ok(())
}

/// Rewind a file to the beginning (REWF).
pub fn rosy_rewf(unit: f64) -> Result<()> {
    let unit_num = unit as u64;
    with_unit_if_open(unit_num, |handle| {
        handle
            .rewind()
            .with_context(|| format!("Failed to rewind file on unit {}", unit_num))
    })
}

/// Step a file back by one record (BACKF); see [`FileHandle::backspace`].
pub fn rosy_backf(unit: impl crate::IntoF64) -> Result<()> {
    let unit_num = unit.into_f64() as u64;
    with_unit_if_open(unit_num, |handle| handle.backspace(unit_num))
}

/// Close a file (CLOSEF).
pub fn rosy_closef(unit: f64) -> Result<()> {
    ensure_registry();
    let unit_num = unit as u64;

    let mut reg = FILE_REGISTRY.lock().unwrap();
    let registry = reg.as_mut().unwrap();

    if let Some(mut handle) = registry.remove(&unit_num) {
        handle
            .flush()
            .with_context(|| format!("Failed to flush file on unit {} before closing", unit_num))?;
    }
    // COSY doesn't error on closing an unopened unit
    Ok(())
}

/// Write a string to a file unit (ASCII WRITE to file).
pub fn rosy_write_to_unit(unit: impl crate::AsF64, content: impl crate::RecstFmt) -> Result<()> {
    let unit = crate::rosy_as_u64(&unit);
    let content = content.recst_fmt();
    rosy_write_to_unit_str(unit, &content)
}

fn rosy_write_to_unit_str(unit: u64, content: &str) -> Result<()> {
    with_unit(unit, "OPENF", |handle| {
        let mut line = Vec::with_capacity(content.len() + 1);
        line.extend_from_slice(content.as_bytes());
        line.push(b'\n');
        // Buffered: the data goes out at the next flush, read, seek or close.
        handle.write_bytes(unit, &line)
    })
}

/// Write bytes already laid out as lines to a file unit.
/// For output gathered from many ranks (`PSWRITE`).
pub fn rosy_write_bytes_to_unit(unit: u64, bytes: &[u8]) -> Result<()> {
    with_unit(unit, "OPENF", |handle| handle.write_bytes(unit, bytes))
}

/// Read a line from a file unit (ASCII READ from file).
/// Returns the line without its line end. Bails on EOF — used by DAREA /
/// DAPRV header parsing where missing data is genuinely an error.
pub fn rosy_read_from_unit(unit: u64) -> Result<String> {
    with_unit(unit, "OPENF", |handle| match handle.read_line(unit)? {
        Some(line) => Ok(String::from_utf8_lossy(&line).into_owned()),
        None => bail!("End of file reached on unit {}", unit),
    })
}

/// READ: one line, without trailing blanks, or `None` at the end of the
/// file (COSY then gives the string '' and goes on; see `RosyFromST`).
pub fn rosy_read_record_from_unit(unit: u64) -> Result<Option<String>> {
    with_unit(unit, "OPENF", |handle| {
        Ok(handle.read_line(unit)?.map(|line| {
            String::from_utf8_lossy(&line)
                .trim_end_matches(' ')
                .to_string()
        }))
    })
}

/// READS: one line as a string, as COSY reads it: trailing blanks are
/// stripped, a blank line (or one of only blanks) is `' '`, and `''` means
/// the end of the file.
///
/// cosy.fox's line loops depend on this: `WHILE LIN # ''; READS 77 LIN;
/// ...; ENDWHILE;` runs to the end of the file, and COPYF / FILE2VE /
/// RFILT test `' '` for a blank line.
pub fn rosy_reads_string_from_unit(unit: u64) -> Result<String> {
    with_unit(unit, "OPENF", |handle| {
        Ok(match handle.read_line(unit)? {
            Some(line) => {
                let text = String::from_utf8_lossy(&line);
                let text = text.trim_end_matches(' ');
                if text.is_empty() {
                    " ".to_string()
                } else {
                    text.to_string()
                }
            }
            None => String::new(),
        })
    })
}

// ============================================================================
// COSY binary files (OPENFB, WRITEB, READB)
// ============================================================================
//
// COSY writes every value with Fortran unformatted sequential records (each
// record is a 4-byte length, the data, and the length again), decoded from
// files written by Intel COSY 10.2:
//
//   record 1:  int4 200907                 (magic; every value starts so)
//   record 2:  int4 type, int4 n
//   n records: int4 i, real8 x              (12 bytes each)
//   DA and CD only, two more records:
//              int4 order, int4 nvars, int4 lew (the DAINI order and
//                                                variable count; lew 1
//                                                when DANOTW gave a
//                                                weight other than 1)
//              int4 w(1..nvars)              (the DANOTW weights, all 1
//                                             when lew is 0)
// (COSY 10.2 mpi_dafox.f WRITEB: NOMAX, NVMAX, LEW, then IEW(1..NVMAX).)
//
// Per type, the n (i, x) records hold:
//   RE (1):  one record (0, value)
//   ST (2):  one record per character (character code, 0)
//   LO (3):  one record (1 for TRUE, 0 for FALSE; 0)
//   CM (4):  (0, real part), (0, imaginary part)
//   VE (5):  one record (0, component) per component
//   DA (8):  one record (monomial number, coefficient) per nonzero term, by
//            increasing number in COSY's numbering (`taylor::cosy_numbering`,
//            which with weights numbers the weighted monomials)
//   CD (9):  two records per nonzero term: (number, real part), (0, imag.)
// A real is therefore 48 bytes, the same bytes as fmmcpp's `binaryOutput`.

/// First record of every COSY binary value.
const COSY_MAGIC: i32 = 200_907;
/// COSY's type codes in binary files.
const COSY_RE: i32 = 1;
const COSY_ST: i32 = 2;
const COSY_LO: i32 = 3;
const COSY_CM: i32 = 4;
const COSY_VE: i32 = 5;
const COSY_DA: i32 = 8;
const COSY_CD: i32 = 9;
/// Largest Fortran record READB accepts: anything bigger is not COSY data
/// (the largest real record is a DA's weight list, 4 bytes per variable).
const MAX_RECORD: usize = 1 << 16;

fn cosy_type_name(kind: i32) -> &'static str {
    match kind {
        COSY_RE => "RE",
        COSY_ST => "ST",
        COSY_LO => "LO",
        COSY_CM => "CM",
        COSY_VE => "VE",
        COSY_DA => "DA",
        COSY_CD => "CD",
        _ => "unknown type",
    }
}

/// One COSY binary value, decoded.
#[derive(Debug, Clone, PartialEq)]
pub struct CosyRecord {
    pub kind: i32,
    pub items: Vec<(i32, f64)>,
    /// DA and CD: the writer's DAINI order and number of variables.
    pub da_order: i32,
    pub da_vars: i32,
    /// DA and CD: the writer's DANOTW weights (COSY's LEW is 1 when one is
    /// not 1). Empty means all 1.
    pub da_weights: Vec<i32>,
}

fn push_frecord(out: &mut Vec<u8>, payload: &[u8]) {
    let len = (payload.len() as u32).to_le_bytes();
    out.extend_from_slice(&len);
    out.extend_from_slice(payload);
    out.extend_from_slice(&len);
}

fn incompatible() -> anyhow::Error {
    anyhow::anyhow!("ERROR IN READB, COSY BINARY DATA IS INCOMPATIBLE")
}

impl CosyRecord {
    fn new(kind: i32, items: Vec<(i32, f64)>) -> Self {
        Self {
            kind,
            items,
            da_order: 0,
            da_vars: 0,
            da_weights: Vec::new(),
        }
    }

    /// The weight of variable `v` (0-based) on the file.
    fn weight(&self, v: usize) -> i32 {
        self.da_weights.get(v).copied().unwrap_or(1)
    }

    /// COSY's LEW: 1 when a weight is not 1.
    fn lew(&self) -> i32 {
        (0..self.da_vars.max(0) as usize).any(|v| self.weight(v) != 1) as i32
    }

    fn has_da_trailer(kind: i32) -> bool {
        kind == COSY_DA || kind == COSY_CD
    }

    /// The bytes COSY writes for this value.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(28 + 20 * self.items.len());
        push_frecord(&mut out, &COSY_MAGIC.to_le_bytes());
        let mut head = self.kind.to_le_bytes().to_vec();
        head.extend_from_slice(&(self.items.len() as i32).to_le_bytes());
        push_frecord(&mut out, &head);
        for &(i, x) in &self.items {
            let mut rec = i.to_le_bytes().to_vec();
            rec.extend_from_slice(&x.to_le_bytes());
            push_frecord(&mut out, &rec);
        }
        if Self::has_da_trailer(self.kind) {
            let mut rec = self.da_order.to_le_bytes().to_vec();
            rec.extend_from_slice(&self.da_vars.to_le_bytes());
            rec.extend_from_slice(&self.lew().to_le_bytes());
            push_frecord(&mut out, &rec);
            let weights: Vec<u8> = (0..self.da_vars.max(0) as usize)
                .flat_map(|v| self.weight(v).to_le_bytes())
                .collect();
            push_frecord(&mut out, &weights);
        }
        out
    }

    /// Decode the bytes of one value (as `rosy_readb_from_unit` returns them).
    pub fn from_bytes(data: &[u8]) -> Result<Self> {
        let mut at = 0usize;
        let mut next = |want: usize| -> Result<&[u8]> {
            let len = data
                .get(at..at + 4)
                .map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize)
                .ok_or_else(incompatible)?;
            let body = data.get(at + 4..at + 4 + len).ok_or_else(incompatible)?;
            let tail = data
                .get(at + 4 + len..at + 8 + len)
                .ok_or_else(incompatible)?;
            if len != want || u32::from_le_bytes(tail.try_into().unwrap()) as usize != len {
                return Err(incompatible());
            }
            at += 8 + len;
            Ok(body)
        };
        let i4 = |b: &[u8], k: usize| i32::from_le_bytes(b[4 * k..4 * k + 4].try_into().unwrap());
        if i4(next(4)?, 0) != COSY_MAGIC {
            return Err(incompatible());
        }
        let head = next(8)?;
        let (kind, n) = (i4(head, 0), i4(head, 1));
        if n < 0 {
            return Err(incompatible());
        }
        let mut rec = CosyRecord::new(kind, Vec::with_capacity((n as usize).min(MAX_RECORD)));
        for _ in 0..n {
            let b = next(12)?;
            rec.items
                .push((i4(b, 0), f64::from_le_bytes(b[4..12].try_into().unwrap())));
        }
        if Self::has_da_trailer(kind) {
            let b = next(12)?;
            rec.da_order = i4(b, 0);
            rec.da_vars = i4(b, 1);
            let lew = i4(b, 2);
            if rec.da_order < 0 || rec.da_vars < 1 || !(0..=1).contains(&lew) {
                return Err(incompatible());
            }
            let w = next(4 * rec.da_vars as usize)?;
            rec.da_weights = (0..rec.da_vars as usize).map(|v| i4(w, v)).collect();
            // A weight other than 1 with LEW 0 (or none with LEW 1) is not
            // what COSY writes.
            if rec.lew() != lew {
                return Err(incompatible());
            }
        }
        Ok(rec)
    }

    /// Fail unless this value has type `kind` (READB into a typed variable).
    fn expect(&self, kind: i32) -> Result<()> {
        if self.kind != kind {
            bail!(
                "READB: the file holds a {} value, but the variable is {}",
                cosy_type_name(self.kind),
                cosy_type_name(kind)
            );
        }
        Ok(())
    }
}

/// Write one value to a binary unit (WRITEB). `data` is a whole COSY value
/// (from `RosyToBinary`).
pub fn rosy_writeb_to_unit(unit: u64, data: &[u8]) -> Result<()> {
    with_unit(unit, "OPENFB", |handle| handle.write_bytes(unit, data))
}

/// Read one Fortran record of `want` bytes, framing included; `None` at the
/// end of the file.  Every record of a COSY value has a known length, so a
/// different length is not COSY data (and nothing is allocated for it).
fn read_frecord(
    handle: &mut FileHandle,
    unit: u64,
    out: &mut Vec<u8>,
    want: usize,
) -> Result<bool> {
    let Some(head) = handle.read_exact_bytes(unit, 4)? else {
        return Ok(false);
    };
    let len = u32::from_le_bytes(head.clone().try_into().unwrap()) as usize;
    if len != want {
        return Err(incompatible()).with_context(|| format!("unit {}", unit));
    }
    let body = handle
        .read_exact_bytes(unit, len + 4)?
        .ok_or_else(incompatible)
        .with_context(|| format!("unit {}: the file ends inside a value", unit))?;
    out.extend_from_slice(&head);
    out.extend_from_slice(&body);
    Ok(true)
}

/// Read one value from a binary unit (READB): its bytes, checked to be one
/// COSY value (magic, header, items, and for DA/CD the trailer). COSY stops
/// on anything else ("COSY BINARY DATA IS INCOMPATIBLE"), as after a BACKF,
/// which steps back one Fortran record, not one value; and on the end of
/// the file ("end-of-file during read").
pub fn rosy_readb_from_unit(unit: u64) -> Result<Vec<u8>> {
    with_unit(unit, "OPENFB", |handle| {
        let mut out = Vec::new();
        if !read_frecord(handle, unit, &mut out, 4)? {
            bail!("End of file during READB on unit {}", unit);
        }
        if out[4..8] != COSY_MAGIC.to_le_bytes() {
            return Err(incompatible()).with_context(|| format!("unit {}", unit));
        }
        let ended =
            || incompatible().context(format!("unit {}: the file ends inside a value", unit));
        if !read_frecord(handle, unit, &mut out, 8)? {
            return Err(ended());
        }
        let kind = i32::from_le_bytes(out[16..20].try_into().unwrap());
        let n = i32::from_le_bytes(out[20..24].try_into().unwrap());
        if n < 0 {
            return Err(incompatible()).with_context(|| format!("unit {}", unit));
        }
        for _ in 0..n {
            if !read_frecord(handle, unit, &mut out, 12)? {
                return Err(ended());
            }
        }
        if CosyRecord::has_da_trailer(kind) {
            let at = out.len();
            if !read_frecord(handle, unit, &mut out, 12)? {
                return Err(ended());
            }
            let nv = i32::from_le_bytes(out[at + 8..at + 12].try_into().unwrap());
            if !(1..=(MAX_RECORD / 4) as i32).contains(&nv) {
                return Err(incompatible()).with_context(|| format!("unit {}", unit));
            }
            if !read_frecord(handle, unit, &mut out, 4 * nv as usize)? {
                return Err(ended());
            }
        }
        Ok(out)
    })
}

/// Trait for serializing Rosy types to COSY's binary format (WRITEB).
pub trait RosyToBinary {
    fn to_binary(&self) -> Result<Vec<u8>>;
}

/// Trait for deserializing Rosy types from COSY's binary format (READB).
pub trait RosyFromBinary: Sized {
    fn from_binary(data: &[u8]) -> Result<Self>;
}

impl RosyToBinary for f64 {
    fn to_binary(&self) -> Result<Vec<u8>> {
        Ok(CosyRecord::new(COSY_RE, vec![(0, *self)]).to_bytes())
    }
}

impl RosyFromBinary for f64 {
    fn from_binary(data: &[u8]) -> Result<Self> {
        let rec = CosyRecord::from_bytes(data)?;
        rec.expect(COSY_RE)?;
        rec.items.first().map(|&(_, x)| x).ok_or_else(incompatible)
    }
}

impl RosyToBinary for String {
    fn to_binary(&self) -> Result<Vec<u8>> {
        let items = self.bytes().map(|b| (b as i32, 0.0)).collect();
        Ok(CosyRecord::new(COSY_ST, items).to_bytes())
    }
}

fn string_of(rec: &CosyRecord) -> String {
    let bytes: Vec<u8> = rec.items.iter().map(|&(c, _)| c as u8).collect();
    match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    }
}

impl RosyFromBinary for String {
    fn from_binary(data: &[u8]) -> Result<Self> {
        let rec = CosyRecord::from_bytes(data)?;
        rec.expect(COSY_ST)?;
        Ok(string_of(&rec))
    }
}

impl RosyToBinary for Vec<f64> {
    fn to_binary(&self) -> Result<Vec<u8>> {
        let items = self.iter().map(|&x| (0, x)).collect();
        Ok(CosyRecord::new(COSY_VE, items).to_bytes())
    }
}

impl RosyFromBinary for Vec<f64> {
    fn from_binary(data: &[u8]) -> Result<Self> {
        let rec = CosyRecord::from_bytes(data)?;
        rec.expect(COSY_VE)?;
        Ok(rec.items.iter().map(|&(_, x)| x).collect())
    }
}

impl RosyToBinary for bool {
    fn to_binary(&self) -> Result<Vec<u8>> {
        Ok(CosyRecord::new(COSY_LO, vec![(*self as i32, 0.0)]).to_bytes())
    }
}

impl RosyFromBinary for bool {
    fn from_binary(data: &[u8]) -> Result<Self> {
        let rec = CosyRecord::from_bytes(data)?;
        rec.expect(COSY_LO)?;
        rec.items
            .first()
            .map(|&(b, _)| b != 0)
            .ok_or_else(incompatible)
    }
}

impl RosyToBinary for num_complex::Complex64 {
    fn to_binary(&self) -> Result<Vec<u8>> {
        Ok(CosyRecord::new(COSY_CM, vec![(0, self.re), (0, self.im)]).to_bytes())
    }
}

impl RosyFromBinary for num_complex::Complex64 {
    fn from_binary(data: &[u8]) -> Result<Self> {
        let rec = CosyRecord::from_bytes(data)?;
        rec.expect(COSY_CM)?;
        match rec.items[..] {
            [(_, re), (_, im)] => Ok(num_complex::Complex64::new(re, im)),
            _ => Err(incompatible()),
        }
    }
}

/// COSY's monomial numbering (shared with DACODE and WRITEM/READM).
pub use crate::taylor::cosy_numbering::cosy_monomials;

/// A DA or CD as COSY records: (number, coefficient) per nonzero term by
/// increasing COSY number (with DANOTW weights, the weighted numbering);
/// `split` turns a coefficient into its records. The trailer holds the
/// DAINI order, the number of variables and the weights.
fn da_record<T: crate::taylor::DACoefficient>(
    da: &crate::taylor::da::DA<T>,
    kind: i32,
    split: impl Fn(i32, T) -> Vec<(i32, f64)>,
    is_zero: impl Fn(&T) -> bool,
) -> Result<Vec<u8>> {
    use crate::taylor::cosy_numbering::{cosy_numbering, runtime_weights};
    let rt = crate::taylor::get_runtime()?;
    let numbering = cosy_numbering(&rt)?;
    let mut terms: Vec<(i32, T)> = Vec::with_capacity(da.nonzero.len());
    for &i in &da.nonzero {
        let c = da.coeffs[i as usize];
        if !is_zero(&c) {
            terms.push((numbering.cosy_number[i as usize] as i32, c));
        }
    }
    terms.sort_by_key(|&(k, _)| k);
    let mut rec = CosyRecord::new(
        kind,
        terms.into_iter().flat_map(|(k, c)| split(k, c)).collect(),
    );
    rec.da_order = rt.init_order as i32;
    rec.da_vars = rt.config.num_vars as i32;
    rec.da_weights = runtime_weights(&rt).iter().map(|&w| w as i32).collect();
    Ok(rec.to_bytes())
}

/// Terms of a COSY DA/CD record as (Rosy monomial index, coefficient
/// records).
///
/// With DANOTW weights on either side, the file must have this program's
/// DAINI order, number of variables and weights, and COSY's READB checks
/// are made with its messages; the numbers are then the current setup's.
/// Without weights, a file from another DAINI setup is translated (COSY
/// stops there): a term of order above the current DAINI order is dropped
/// (truncated, as DANOT would); one in a variable this program doesn't
/// have is an error.
fn da_terms<'a>(rec: &'a CosyRecord, per_term: usize) -> Result<Vec<(u32, &'a [(i32, f64)])>> {
    use crate::taylor::cosy_numbering::{cosy_numbering, runtime_weights};
    let rt = crate::taylor::get_runtime()?;
    let (order, nv) = (rt.init_order, rt.config.num_vars);
    let weights = runtime_weights(&rt);
    let lew = weights.iter().any(|&w| w != 1) as i32;
    if rec.items.len() % per_term != 0 {
        return Err(incompatible());
    }
    let mut out = Vec::with_capacity(rec.items.len() / per_term);
    if lew == 1 || rec.lew() == 1 {
        if rec.da_order != order as i32 || rec.da_vars != nv as i32 {
            bail!(
                "$$$ ERROR IN READB, DAINI SETUP IS INCOMPATIBLE.\n    DAINI: ORDER, DIMENSION = {order} {nv}\n    BINARY DATA: {} {}",
                rec.da_order,
                rec.da_vars
            );
        }
        if rec.lew() != lew {
            bail!(
                "$$$ ERROR IN READB, DA WEIGHT IS INCOMPATIBLE.\n    DA WEIGHT: (0: OFF, 1: ON) = {lew}\n    BINARY DATA: {}",
                rec.lew()
            );
        }
        for (v, &w) in weights.iter().enumerate() {
            if rec.weight(v) != w as i32 {
                bail!(
                    "$$$ ERROR IN READB, DA WEIGHT MISMATCHES.\n    DA WEIGHT ({}) = {w}\n    WEIGHT IN BINARY DATA: {}",
                    v + 1,
                    rec.weight(v)
                );
            }
        }
        let numbering = cosy_numbering(&rt)?;
        for chunk in rec.items.chunks(per_term) {
            let idx = usize::try_from(chunk[0].0 - 1)
                .ok()
                .and_then(|k| numbering.rosy_index.get(k))
                .ok_or_else(incompatible)?;
            out.push((*idx, chunk));
        }
        return Ok(out);
    }
    let list = cosy_monomials(rec.da_order as u32, rec.da_vars as usize);
    for chunk in rec.items.chunks(per_term) {
        let k = chunk[0].0;
        let exps = usize::try_from(k - 1)
            .ok()
            .and_then(|i| list.get(i))
            .ok_or_else(incompatible)?;
        if exps.iter().skip(nv).any(|&e| e != 0) {
            bail!(
                "READB: the DA on the file uses {} variables, this program has {}",
                rec.da_vars,
                nv
            );
        }
        let mut e = [0u8; crate::taylor::MAX_VARS];
        for (v, &x) in exps.iter().take(nv).enumerate() {
            e[v] = x;
        }
        let m = crate::taylor::Monomial::new(e);
        if m.total_order as u32 <= order {
            let idx = *rt.monomial_index.get(&m).ok_or_else(incompatible)?;
            out.push((idx, chunk));
        }
    }
    Ok(out)
}

impl RosyToBinary for crate::taylor::DA {
    fn to_binary(&self) -> Result<Vec<u8>> {
        da_record(self, COSY_DA, |k, c| vec![(k, c)], |c| *c == 0.0)
    }
}

impl RosyFromBinary for crate::taylor::DA {
    fn from_binary(data: &[u8]) -> Result<Self> {
        let rec = CosyRecord::from_bytes(data)?;
        rec.expect(COSY_DA)?;
        // COSY's READB copies the cells: nothing is truncated at DANOT or
        // dropped below DAEPS.
        let cells = da_terms(&rec, 1)?;
        Ok(Self::from_cells(
            cells.into_iter().map(|(i, c)| (i, c[0].1)),
        ))
    }
}

impl RosyToBinary for crate::taylor::CD {
    fn to_binary(&self) -> Result<Vec<u8>> {
        da_record(
            self,
            COSY_CD,
            |k, c| vec![(k, c.re), (0, c.im)],
            |c| c.re == 0.0 && c.im == 0.0,
        )
    }
}

impl RosyFromBinary for crate::taylor::CD {
    fn from_binary(data: &[u8]) -> Result<Self> {
        let rec = CosyRecord::from_bytes(data)?;
        rec.expect(COSY_CD)?;
        let cells = da_terms(&rec, 2)?;
        Ok(Self::from_cells(cells.into_iter().map(|(i, c)| {
            (i, num_complex::Complex64::new(c[0].1, c[1].1))
        })))
    }
}

/// An untyped cell (ANY) writes whatever it holds.
impl RosyToBinary for crate::RosyValue {
    fn to_binary(&self) -> Result<Vec<u8>> {
        use crate::RosyValue as V;
        match self {
            V::RE(x) => x.to_binary(),
            V::ST(s) => s.to_binary(),
            V::LO(b) => b.to_binary(),
            V::CM(c) => c.to_binary(),
            V::VE(v) => v.to_binary(),
            V::DA(d) => d.to_binary(),
            V::CD(c) => c.to_binary(),
            // A vector held in an untyped cell can be a list of reals.
            V::Arr(items) => items
                .iter()
                .map(|x| match x {
                    V::RE(r) => Ok(*r),
                    _ => bail!("WRITEB of an array: COSY writes one value at a time"),
                })
                .collect::<Result<Vec<f64>>>()?
                .to_binary(),
        }
    }
}

/// READB into an untyped cell (ANY) takes the value's own type from the
/// file, as COSY does (rosy-team/rosy#123 finding 2).
impl RosyFromBinary for crate::RosyValue {
    fn from_binary(data: &[u8]) -> Result<Self> {
        use crate::RosyValue as V;
        Ok(match CosyRecord::from_bytes(data)?.kind {
            COSY_RE => V::RE(f64::from_binary(data)?),
            COSY_ST => V::ST(String::from_binary(data)?),
            COSY_LO => V::LO(bool::from_binary(data)?),
            COSY_CM => V::CM(num_complex::Complex64::from_binary(data)?),
            COSY_VE => V::VE(Vec::<f64>::from_binary(data)?),
            COSY_DA => V::DA(crate::taylor::DA::from_binary(data)?),
            COSY_CD => V::CD(crate::taylor::CD::from_binary(data)?),
            k => bail!("READB: COSY type {} is not supported", k),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> (std::path::PathBuf, String) {
        let path = std::env::temp_dir().join(format!("rosy-{}-{name}", std::process::id()));
        let s = path.to_str().unwrap().to_string();
        let _ = std::fs::remove_file(&path);
        (path, s)
    }

    // The unit registry is shared by the whole process, and closing all
    // files closes every test's units: these run one at a time.
    #[serial_test::serial(file_units)]
    #[test]
    fn rewriting_a_file_shorter_leaves_no_stale_tail() {
        // PHAD rewrites PHAD_TEMP.bin with fewer particles after a loss.
        let (path, p) = temp("shorter.txt");
        rosy_openf(191.0, &p, "unknown").unwrap();
        for line in ["first line", "second line", "third line"] {
            rosy_write_to_unit(191u64 as f64, line.to_string()).unwrap();
        }
        rosy_closef(191.0).unwrap();
        rosy_openf(191.0, &p, "unknown").unwrap();
        rosy_write_to_unit(191u64 as f64, "new".to_string()).unwrap();
        rosy_closef(191.0).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new\n");
        let _ = std::fs::remove_file(&path);
    }

    #[serial_test::serial(file_units)]
    #[test]
    fn binary_rewrite_shorter_is_truncated_too() {
        let (path, p) = temp("shorter.bin");
        rosy_openfb(192.0, &p, "unknown").unwrap();
        for v in [1.0f64, 2.0, 3.0] {
            rosy_writeb_to_unit(192, &v.to_binary().unwrap()).unwrap();
        }
        rosy_closef(192.0).unwrap();
        rosy_openfb(192.0, &p, "unknown").unwrap();
        rosy_writeb_to_unit(192, &4.0f64.to_binary().unwrap()).unwrap();
        rosy_closef(192.0).unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().len(),
            48,
            "one record left"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[serial_test::serial(file_units)]
    #[test]
    fn reading_a_file_does_not_truncate_it() {
        let (path, p) = temp("readonly.txt");
        std::fs::write(&path, "a\nb\nc\n").unwrap();
        rosy_openf(193.0, &p, "unknown").unwrap();
        rosy_closef(193.0).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "a\nb\nc\n");
        let _ = std::fs::remove_file(&path);
    }

    #[serial_test::serial(file_units)]
    #[test]
    fn closing_all_files_at_exit_truncates_open_ones() {
        let (path, p) = temp("atexit.txt");
        std::fs::write(&path, "old old old old\n").unwrap();
        rosy_openf(194.0, &p, "unknown").unwrap();
        rosy_write_to_unit(194u64 as f64, "x".to_string()).unwrap();
        // Program ends (or QUITs) with the unit still open.
        rosy_close_all_files();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "x\n");
        let _ = std::fs::remove_file(&path);
    }

    /// Rosy's own buffers are 64 KiB (read-ahead and writes) and BACKF
    /// scans back 4 KiB at a time: files and records across those sizes.
    #[serial_test::serial(file_units)]
    #[test]
    fn positions_across_buffer_sizes() {
        let (path, p) = temp("big.txt");
        let line = |i: usize| format!("{:031}", i); // 32 bytes with '\n'
        rosy_openf(195.0, &p, "unknown").unwrap();
        for i in 0..3000 {
            rosy_write_to_unit(195.0, line(i)).unwrap();
        }
        rosy_rewf(195.0).unwrap();
        assert_eq!(rosy_read_from_unit(195).unwrap(), line(0));
        rosy_closef(195.0).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 96000);

        // Read past the 64 KiB read-ahead (line 2048 starts at 65536), then
        // write: the file ends right after the new record.
        rosy_openf(195.0, &p, "unknown").unwrap();
        for i in 0..2100 {
            assert_eq!(rosy_read_from_unit(195).unwrap(), line(i));
        }
        rosy_write_to_unit(195.0, "end".to_string()).unwrap();
        rosy_closef(195.0).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.len(), 2100 * 32 + 4);
        assert!(text.ends_with(&format!("{}\nend\n", line(2099))));

        // A record longer than BACKF's 4 KiB scan, between two short ones.
        let long = "x".repeat(10000);
        rosy_openf(195.0, &p, "replace").unwrap();
        for l in ["a", long.as_str(), "b"] {
            rosy_write_to_unit(195.0, l.to_string()).unwrap();
        }
        rosy_closef(195.0).unwrap();
        rosy_openf(195.0, &p, "old").unwrap();
        for _ in 0..3 {
            rosy_read_from_unit(195).unwrap();
        }
        rosy_backf(195.0).unwrap();
        rosy_backf(195.0).unwrap();
        assert_eq!(rosy_read_from_unit(195).unwrap(), long);
        rosy_backf(195.0).unwrap();
        rosy_backf(195.0).unwrap();
        assert_eq!(rosy_read_from_unit(195).unwrap(), "a");
        rosy_closef(195.0).unwrap();
        let _ = std::fs::remove_file(&path);
    }

    /// COSY stops on these: 'OLD' on a missing file ("forrtl: severe (29):
    /// file not found"), 'NEW' on an existing one ("severe (10): cannot
    /// overwrite existing file"), an unknown status ("severe (45): keyword
    /// value error in OPEN statement").  Rosy must stop too.
    #[serial_test::serial(file_units)]
    #[test]
    fn openf_refuses_what_cosy_refuses() {
        let (path, p) = temp("status.txt");
        let err = rosy_openf(196.0, &p, "OLD").unwrap_err();
        assert!(format!("{err:#}").contains("file not found"), "{err:#}");
        assert!(!path.exists(), "'OLD' must not create the file");
        std::fs::write(&path, "keep\n").unwrap();
        let err = rosy_openf(196.0, &p, " new ").unwrap_err();
        assert!(format!("{err:#}").contains("may already exist"), "{err:#}");
        assert!(rosy_openf(196.0, &p, "BOGUS").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "keep\n");
        // A file we may only read still opens 'OLD', read-only.
        let mut perm = std::fs::metadata(&path).unwrap().permissions();
        perm.set_readonly(true);
        std::fs::set_permissions(&path, perm.clone()).unwrap();
        rosy_openf(196.0, &p, "OLD").unwrap();
        assert_eq!(rosy_read_from_unit(196).unwrap(), "keep");
        assert!(rosy_write_to_unit(196.0, "x".to_string()).is_err());
        rosy_closef(196.0).unwrap();
        #[allow(clippy::permissions_set_readonly_false)]
        perm.set_readonly(false);
        std::fs::set_permissions(&path, perm).unwrap();
        let _ = std::fs::remove_file(&path);
    }

    /// READ at the end of a file: '' into a string or an untyped cell, and
    /// again on the next READ; a real can't hold '' and stops.
    #[serial_test::serial(file_units)]
    #[test]
    fn read_at_end_of_file() {
        use crate::intrinsics::from_st::RosyFromST;
        let (path, p) = temp("eof.txt");
        std::fs::write(&path, "1.5  \n").unwrap();
        rosy_openf(197.0, &p, "old").unwrap();
        assert_eq!(
            rosy_read_record_from_unit(197).unwrap().as_deref(),
            Some("1.5")
        );
        assert_eq!(rosy_read_record_from_unit(197).unwrap(), None);
        assert_eq!(rosy_read_record_from_unit(197).unwrap(), None);
        rosy_closef(197.0).unwrap();
        assert_eq!(String::rosy_at_end_of_file().unwrap(), "");
        assert!(matches!(
            crate::RosyValue::rosy_at_end_of_file().unwrap(),
            crate::RosyValue::ST(s) if s.is_empty()
        ));
        assert!(f64::rosy_at_end_of_file().is_err());
        let _ = std::fs::remove_file(&path);
    }

    /// COSY's 48 bytes for the real 1.5 (Intel COSY 10.2, WRITEB).
    const COSY_RE_1_5: [u8; 48] = [
        0x04, 0, 0, 0, 0xcb, 0x10, 0x03, 0, 0x04, 0, 0, 0, 0x08, 0, 0, 0, //
        0x01, 0, 0, 0, 0x01, 0, 0, 0, 0x08, 0, 0, 0, 0x0c, 0, 0, 0, //
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xf8, 0x3f, 0x0c, 0, 0, 0,
    ];

    #[serial_test::serial(file_units)]
    #[test]
    fn cosy_real_record_round_trip() {
        let rec = 1.5f64.to_binary().unwrap();
        assert_eq!(rec, COSY_RE_1_5);
        assert_eq!(f64::from_binary(&rec).unwrap(), 1.5);

        let (path, p) = temp("re.bin");
        rosy_openfb(190.0, &p, "replace").unwrap();
        rosy_writeb_to_unit(190, &1.5f64.to_binary().unwrap()).unwrap();
        rosy_writeb_to_unit(190, &(-2.0f64).to_binary().unwrap()).unwrap();
        rosy_closef(190.0).unwrap();
        let raw = std::fs::read(&path).unwrap();
        assert_eq!(raw.len(), 96);
        assert_eq!(raw[..48], COSY_RE_1_5);
        rosy_openfb(190.0, &p, "old").unwrap();
        let first = rosy_readb_from_unit(190).unwrap();
        assert_eq!(first, COSY_RE_1_5);
        assert_eq!(
            f64::from_binary(&rosy_readb_from_unit(190).unwrap()).unwrap(),
            -2.0
        );
        rosy_closef(190.0).unwrap();
        let _ = std::fs::remove_file(&path);
    }

    /// A vector is (5, n) and n records (0, x): 28 + 20 n bytes (COSY wrote
    /// 88 bytes for 10&20&30).  COSY also reads n = 1 and n = 0 (checked
    /// with hand-made files: TYPE 5, LENGTH 1 and 0).
    #[test]
    fn vectors_of_any_length() {
        for v in [vec![10.0, 20.0, 30.0], vec![7.5], vec![]] {
            let rec = v.to_binary().unwrap();
            assert_eq!(rec.len(), 28 + 20 * v.len());
            assert_eq!(rec[16..24], [5, 0, 0, 0, v.len() as u8, 0, 0, 0]);
            assert_eq!(Vec::<f64>::from_binary(&rec).unwrap(), v);
        }
    }

    /// COSY stops where the data isn't one of its values: after a BACKF
    /// (one Fortran record back, mid-value: "ERROR IN READB, COSY BINARY
    /// DATA IS INCOMPATIBLE"), at the end of the file ("forrtl: severe
    /// (24): end-of-file during read"), on foreign bytes, and on a value of
    /// another type than the variable's.
    #[serial_test::serial(file_units)]
    #[test]
    fn readb_refuses_what_is_not_a_cosy_value() {
        let (path, p) = temp("bad.bin");
        rosy_openfb(198.0, &p, "replace").unwrap();
        for x in [1.0f64, 2.0] {
            rosy_writeb_to_unit(198, &x.to_binary().unwrap()).unwrap();
        }
        rosy_closef(198.0).unwrap();
        rosy_openfb(198.0, &p, "old").unwrap();
        rosy_readb_from_unit(198).unwrap();
        rosy_readb_from_unit(198).unwrap();
        rosy_backf(198.0).unwrap();
        let err = rosy_readb_from_unit(198).unwrap_err();
        assert!(format!("{err:#}").contains("INCOMPATIBLE"), "{err:#}");
        rosy_rewf(198.0).unwrap();
        rosy_readb_from_unit(198).unwrap();
        rosy_readb_from_unit(198).unwrap();
        let err = rosy_readb_from_unit(198).unwrap_err();
        assert!(format!("{err:#}").contains("End of file"), "{err:#}");
        rosy_closef(198.0).unwrap();

        // Rosy's old vector format (8-byte length, then the values), and a
        // length field far beyond the file: an error, not a huge allocation.
        let mut old = 24u64.to_le_bytes().to_vec();
        old.extend([1.0f64, 2.0, 3.0].iter().flat_map(|x| x.to_le_bytes()));
        std::fs::write(&path, &old).unwrap();
        rosy_openfb(198.0, &p, "old").unwrap();
        assert!(rosy_readb_from_unit(198).is_err());
        rosy_closef(198.0).unwrap();
        std::fs::write(&path, [0x0a, 0, 0, 0xff, 1, 2, 3]).unwrap();
        rosy_openfb(198.0, &p, "old").unwrap();
        assert!(rosy_readb_from_unit(198).is_err());
        rosy_closef(198.0).unwrap();

        let err = Vec::<f64>::from_binary(&COSY_RE_1_5).unwrap_err();
        assert!(format!("{err:#}").contains("holds a RE value"), "{err:#}");
        assert!(bool::from_binary(&COSY_RE_1_5).is_err());
        let _ = std::fs::remove_file(&path);
    }

    // ---- Checks added after a mutation review of this file -------------

    /// An explicit flush (OS, PLOOP, opening a file) moves the descriptor;
    /// a BACKF after more writes must still find the right record.
    #[serial_test::serial(file_units)]
    #[test]
    fn backf_after_a_flush_between_writes() {
        let (path, p) = temp("flushbf.txt");
        rosy_openf(199.0, &p, "replace").unwrap();
        rosy_write_to_unit(199.0, "A".to_string()).unwrap();
        rosy_flush_all_files().unwrap();
        rosy_write_to_unit(199.0, "B".to_string()).unwrap();
        rosy_backf(199.0).unwrap();
        rosy_write_to_unit(199.0, "D".to_string()).unwrap();
        rosy_closef(199.0).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "A\nD\n");
        let _ = std::fs::remove_file(&path);
    }

    /// Writes are buffered (one line is not one system call) up to 64 KiB.
    #[serial_test::serial(file_units)]
    #[test]
    fn writes_are_buffered_up_to_64_kib() {
        let (path, p) = temp("buffered.txt");
        rosy_openf(199.0, &p, "replace").unwrap();
        rosy_write_to_unit(199.0, "x".to_string()).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 0, "still buffered");
        rosy_write_to_unit(199.0, "y".repeat(70000)).unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().len(),
            70003,
            "written out"
        );
        rosy_closef(199.0).unwrap();
        let _ = std::fs::remove_file(&path);
    }

    /// 'APPEND' (not in COSY) writes after what is there and can't be read.
    #[serial_test::serial(file_units)]
    #[test]
    fn append_writes_at_the_end_and_is_write_only() {
        let (path, p) = temp("append.txt");
        std::fs::write(&path, "x\n").unwrap();
        rosy_openf(199.0, &p, "APPEND").unwrap();
        rosy_write_to_unit(199.0, "y".to_string()).unwrap();
        let err = rosy_read_from_unit(199).unwrap_err();
        assert!(
            format!("{err:#}").contains("not open for reading"),
            "{err:#}"
        );
        rosy_closef(199.0).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "x\ny\n");
        let _ = std::fs::remove_file(&path);
    }

    /// PSWRITE's already-formatted lines land in order with WRITE's.
    #[serial_test::serial(file_units)]
    #[test]
    fn write_bytes_to_unit_writes_them() {
        let (path, p) = temp("bytes.txt");
        rosy_openf(199.0, &p, "replace").unwrap();
        rosy_write_bytes_to_unit(199, b"p\nq\n").unwrap();
        rosy_write_to_unit(199.0, "r".to_string()).unwrap();
        rosy_rewf(199.0).unwrap();
        assert_eq!(rosy_read_from_unit(199).unwrap(), "p");
        rosy_closef(199.0).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "p\nq\nr\n");
        let _ = std::fs::remove_file(&path);
    }

    /// A value whose records straddle the 64 KiB read-ahead (the ST of 68
    /// bytes in front puts a 16-byte read of value 1363 across byte 65536).
    #[serial_test::serial(file_units)]
    #[test]
    fn binary_values_across_the_read_buffer() {
        let (path, p) = temp("many.bin");
        rosy_openfb(199.0, &p, "replace").unwrap();
        rosy_writeb_to_unit(199, &"ab".to_string().to_binary().unwrap()).unwrap();
        for i in 0..1400 {
            rosy_writeb_to_unit(199, &(i as f64 + 0.25).to_binary().unwrap()).unwrap();
        }
        rosy_closef(199.0).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 68 + 1400 * 48);
        rosy_openfb(199.0, &p, "old").unwrap();
        assert_eq!(
            String::from_binary(&rosy_readb_from_unit(199).unwrap()).unwrap(),
            "ab"
        );
        for i in 0..1400 {
            let x = f64::from_binary(&rosy_readb_from_unit(199).unwrap()).unwrap();
            assert_eq!(x, i as f64 + 0.25, "value {i}");
        }
        assert!(rosy_readb_from_unit(199).is_err());
        rosy_closef(199.0).unwrap();
        let _ = std::fs::remove_file(&path);
    }

    /// BACKF on a binary unit less than one record in (here after a text
    /// READ of 3 bytes) goes to the start.  (`pos <= 8` instead of `pos < 8`
    /// is the same: 8 bytes in means one empty record, whose start is 0.)
    #[serial_test::serial(file_units)]
    #[test]
    fn binary_backf_near_the_start() {
        let (path, p) = temp("short.bin");
        std::fs::write(&path, "ab\ncd\n").unwrap();
        rosy_openfb(199.0, &p, "old").unwrap();
        assert_eq!(rosy_read_from_unit(199).unwrap(), "ab");
        rosy_backf(199.0).unwrap();
        assert_eq!(rosy_read_from_unit(199).unwrap(), "ab");
        rosy_closef(199.0).unwrap();
        let _ = std::fs::remove_file(&path);
    }

    /// SCRATCH: names already taken are skipped, the file leaves no name
    /// behind (Unix), and a folder that can't hold it is an error.
    #[test]
    fn scratch_file_names() {
        let (dir, _) = temp("scratchdir");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        let pid = std::process::id();
        for n in 0..200 {
            std::fs::write(dir.join(format!("rosy-scratch-{pid}-{n}")), "taken").unwrap();
        }
        let (mut f, kept) = scratch_file(&dir).unwrap();
        f.write_all(b"data").unwrap();
        let names = std::fs::read_dir(&dir).unwrap().count();
        if cfg!(unix) {
            assert!(kept.is_none());
            assert_eq!(names, 200, "the scratch file's name is gone");
        }
        for e in std::fs::read_dir(&dir).unwrap() {
            assert_eq!(std::fs::read(e.unwrap().path()).unwrap(), b"taken");
        }
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(scratch_file(&dir).is_err(), "folder no longer exists");
    }

    /// 'OLD' falls back to read-only only for a permission error: a folder
    /// is not a file.
    #[serial_test::serial(file_units)]
    #[test]
    fn openf_old_refuses_a_folder() {
        let (dir, d) = temp("olddir");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        assert!(rosy_openf(199.0, &d, "OLD").is_err());
        std::fs::remove_dir(&dir).unwrap();
    }

    fn da_record(kind: i32, items: Vec<(i32, f64)>, order: i32, vars: i32) -> Vec<u8> {
        let mut r = CosyRecord::new(kind, items);
        r.da_order = order;
        r.da_vars = vars;
        r.to_bytes()
    }

    /// A typed READB names both types when they differ.
    #[test]
    fn type_mismatch_names_both_types() {
        let cases: Vec<(Vec<u8>, &str)> = vec![
            ("s".to_string().to_binary().unwrap(), "ST"),
            (true.to_binary().unwrap(), "LO"),
            (
                num_complex::Complex64::new(1.0, 2.0).to_binary().unwrap(),
                "CM",
            ),
            (vec![1.0].to_binary().unwrap(), "VE"),
            (da_record(COSY_DA, vec![], 2, 2), "DA"),
            (da_record(COSY_CD, vec![], 2, 2), "CD"),
            (CosyRecord::new(77, vec![]).to_bytes(), "unknown type"),
        ];
        for (bytes, name) in cases {
            let err = f64::from_binary(&bytes).unwrap_err();
            assert_eq!(
                format!("{err:#}"),
                format!("READB: the file holds a {name} value, but the variable is RE")
            );
        }
        let err = Vec::<f64>::from_binary(&COSY_RE_1_5).unwrap_err();
        assert!(format!("{err:#}").contains("holds a RE value, but the variable is VE"));
        assert!(crate::RosyValue::from_binary(&CosyRecord::new(77, vec![]).to_bytes()).is_err());
    }

    /// Malformed records: a trailing length that doesn't match, a record of
    /// the wrong length, DA trailers out of range.
    #[test]
    fn malformed_records_are_refused() {
        let mut bad_tail = COSY_RE_1_5.to_vec();
        bad_tail[44] = 0x0d;
        assert!(f64::from_binary(&bad_tail).is_err());
        let mut wrong_len = Vec::new();
        push_frecord(&mut wrong_len, &COSY_MAGIC.to_le_bytes());
        push_frecord(&mut wrong_len, &[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(CosyRecord::from_bytes(&wrong_len).is_err());
        assert!(CosyRecord::from_bytes(&COSY_RE_1_5[..40]).is_err());
        assert!(CosyRecord::from_bytes(&da_record(COSY_DA, vec![], -1, 2)).is_err());
        assert!(CosyRecord::from_bytes(&da_record(COSY_DA, vec![], 0, 2)).is_ok());
        assert!(CosyRecord::from_bytes(&da_record(COSY_DA, vec![], 2, 0)).is_err());
        let one = CosyRecord::from_bytes(&da_record(COSY_DA, vec![(1, 2.5)], 2, 1)).unwrap();
        assert_eq!(
            (one.da_order, one.da_vars, one.items),
            (2, 1, vec![(1, 2.5)])
        );
    }

    /// READB on a file: a record of another length than COSY's, and a DA
    /// claiming more variables than any COSY build has (20000 > 16384).
    #[serial_test::serial(file_units)]
    #[test]
    fn readb_refuses_bad_lengths() {
        let (path, p) = temp("lens.bin");
        let mut wrong = Vec::new();
        push_frecord(&mut wrong, &COSY_MAGIC.to_le_bytes());
        push_frecord(&mut wrong, &[1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]);
        std::fs::write(&path, &wrong).unwrap();
        rosy_openfb(199.0, &p, "old").unwrap();
        assert!(rosy_readb_from_unit(199).is_err());
        rosy_closef(199.0).unwrap();

        let mut huge = Vec::new();
        push_frecord(&mut huge, &COSY_MAGIC.to_le_bytes());
        push_frecord(&mut huge, &[8, 0, 0, 0, 0, 0, 0, 0]);
        let mut trailer = 3i32.to_le_bytes().to_vec();
        trailer.extend(20000i32.to_le_bytes());
        trailer.extend(0i32.to_le_bytes());
        push_frecord(&mut huge, &trailer);
        push_frecord(&mut huge, &vec![1u8; 80000]);
        std::fs::write(&path, &huge).unwrap();
        rosy_openfb(199.0, &p, "old").unwrap();
        assert!(rosy_readb_from_unit(199).is_err());
        rosy_closef(199.0).unwrap();
        let _ = std::fs::remove_file(&path);
    }

    /// Run `f` with DAINI order/nvars on this thread.
    fn with_daini(order: u32, nvars: usize, f: impl FnOnce()) {
        if crate::taylor::config::is_initialized() {
            crate::taylor::cleanup_taylor();
        }
        crate::taylor::init_taylor(order, nvars).unwrap();
        f();
        crate::taylor::cleanup_taylor();
    }

    fn mono(e: &[u8]) -> crate::taylor::Monomial {
        let mut a = [0u8; crate::taylor::MAX_VARS];
        a[..e.len()].copy_from_slice(e);
        crate::taylor::Monomial::new(a)
    }

    /// COSY's own file of every type (statements/io/cosy_bin/values.bin,
    /// written by Intel COSY 10.2): READB decodes each value, and WRITEB of
    /// the decoded values gives the file again, byte for byte.
    #[serial_test::serial(file_units)]
    #[test]
    fn cosy_values_file_reads_and_writes_back_identically() {
        const COSY: &[u8] = include_bytes!(
            "../../../rosy-compiler/tests/constructs/statements/io/cosy_bin/values.bin"
        );
        with_daini(3, 3, || {
            use crate::RosyValue as V;
            let (path, p) = temp("cosyvalues.bin");
            std::fs::write(&path, COSY).unwrap();
            rosy_openfb(199.0, &p, "old").unwrap();
            let values: Vec<V> = (0..13)
                .map(|_| V::from_binary(&rosy_readb_from_unit(199).unwrap()).unwrap())
                .collect();
            assert!(
                rosy_readb_from_unit(199).is_err(),
                "13 values, then the end"
            );
            rosy_closef(199.0).unwrap();
            assert!(matches!(values[0], V::RE(x) if x == 1.5));
            assert!(matches!(values[1], V::RE(x) if x == -1.0 / 3.0));
            assert!(matches!(values[2], V::LO(false)));
            assert!(matches!(values[3], V::LO(true)));
            assert!(matches!(values[4], V::CM(c) if c == num_complex::Complex64::new(-1.5, -2.0)));
            assert!(matches!(&values[5], V::VE(v) if *v == vec![10.0, -20.0, 0.125]));
            assert!(matches!(&values[6], V::ST(s) if s == "AbC d"));
            assert!(matches!(&values[7], V::ST(s) if s.is_empty()));
            assert!(matches!(&values[8], V::ST(s) if s == "it's \"q\""));
            let V::DA(d) = &values[9] else {
                panic!("DA expected")
            };
            assert_eq!(d.num_terms(), 5);
            for (e, c) in [
                ([0, 0, 0], 1.5),
                ([1, 0, 0], 2.0),
                ([1, 1, 0], 3.0),
                ([0, 1, 1], 7.0),
                ([0, 0, 3], -0.25),
            ] {
                assert_eq!(d.get_coeff(&mono(&e)), c, "{e:?}");
            }
            assert!(matches!(&values[10], V::DA(z) if z.is_zero()));
            assert!(
                matches!(&values[11], V::DA(k) if k.num_terms() == 1 && k.constant_part() == 4.0)
            );
            let V::CD(q) = &values[12] else {
                panic!("CD expected")
            };
            assert_eq!(
                q.get_coeff(&mono(&[1, 0, 1])),
                num_complex::Complex64::new(0.5, -1.0)
            );
            assert_eq!(
                q.get_coeff(&mono(&[0, 1, 0])),
                num_complex::Complex64::new(0.0, 3.0)
            );

            // Back through WRITEB, into a file.
            rosy_openfb(199.0, &p, "replace").unwrap();
            for v in &values {
                rosy_writeb_to_unit(199, &v.to_binary().unwrap()).unwrap();
            }
            rosy_closef(199.0).unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), COSY);
            let _ = std::fs::remove_file(&path);
        });
    }

    /// All 84 monomials of 6 variables at order 3 (cosy_bin/da6.bin, from
    /// COSY): decoded and encoded again to the same bytes.
    #[test]
    fn cosy_da6_file_round_trip() {
        const COSY: &[u8] = include_bytes!(
            "../../../rosy-compiler/tests/constructs/statements/io/cosy_bin/da6.bin"
        );
        with_daini(3, 6, || {
            let d = crate::taylor::DA::from_binary(COSY).unwrap();
            assert_eq!(d.num_terms(), 84);
            // Coefficient 1 + e1 + 10 e2 + ... + 100000 e6.
            assert_eq!(d.get_coeff(&mono(&[0, 0, 0, 0, 0, 0])), 1.0);
            assert_eq!(d.get_coeff(&mono(&[1, 0, 2, 0, 0, 0])), 202.0);
            assert_eq!(d.get_coeff(&mono(&[0, 0, 0, 1, 1, 1])), 111001.0);
            assert_eq!(d.to_binary().unwrap(), COSY);
        });
    }

    /// A DA written with more variables or a higher order than this
    /// program's DAINI: terms within its variables and order are kept,
    /// higher orders dropped, a term in a missing variable is an error.
    #[test]
    fn da_from_a_larger_daini() {
        with_daini(2, 2, || {
            // DAINI 3 3 numbers: 1 = 1, 2 = x1, 5 = x1 x2, 7 = x1^3, 13 = x2 x3.
            let ok = da_record(COSY_DA, vec![(1, 1.5), (2, 2.0), (5, 3.0), (7, 9.0)], 3, 3);
            let d = crate::taylor::DA::from_binary(&ok).unwrap();
            assert_eq!(d.num_terms(), 3);
            assert_eq!(d.get_coeff(&mono(&[1, 1])), 3.0);
            assert_eq!(d.get_coeff(&mono(&[1, 0])), 2.0);
            let bad = da_record(COSY_DA, vec![(1, 1.5), (13, 7.0)], 3, 3);
            let err = crate::taylor::DA::from_binary(&bad).unwrap_err();
            assert!(format!("{err:#}").contains("uses 3 variables, this program has 2"));
            let out_of_range = da_record(COSY_DA, vec![(21, 1.0)], 3, 3);
            assert!(crate::taylor::DA::from_binary(&out_of_range).is_err());
        });
    }

    /// Run `f` under DANOTW `weights` and DAINI order/nvars on this thread.
    fn with_weighted_daini(weights: Vec<u32>, order: u32, nvars: usize, f: impl FnOnce()) {
        if crate::taylor::config::is_initialized() {
            crate::taylor::cleanup_taylor();
        }
        crate::taylor::set_weight_vector(weights).unwrap();
        crate::taylor::init_taylor(order, nvars).unwrap();
        f();
        crate::taylor::cleanup_taylor();
    }

    const COSY_W121: &[u8] =
        include_bytes!("../../../rosy-compiler/tests/constructs/statements/io/cosy_bin/w121.bin");

    /// A DA and a CD that Intel COSY 10.2 wrote under DANOTW (1,2,1),
    /// DAINI 4 3 (cosy_bin/w121.bin, fx_daio2_wb1.fox): trailer (4, 3, 1)
    /// and weights 1 2 1. Decoded and encoded again to the same bytes.
    #[test]
    #[serial_test::serial]
    fn cosy_weighted_file_round_trip() {
        let x_len = 12 + 16 + 8 * 20 + 20 + 20;
        let (x_bytes, c_bytes) = COSY_W121.split_at(x_len);
        let rec = CosyRecord::from_bytes(x_bytes).unwrap();
        assert_eq!((rec.da_order, rec.da_vars, rec.lew()), (4, 3, 1));
        assert_eq!(rec.da_weights, vec![1, 2, 1]);
        with_weighted_daini(vec![1, 2, 1], 4, 3, || {
            let x = crate::taylor::DA::from_binary(x_bytes).unwrap();
            assert_eq!(x.num_terms(), 8);
            // x2 has weight 2: one power is stored as exponent 2.
            assert_eq!(x.get_coeff(&mono(&[0, 2, 0])), 3.0);
            assert_eq!(x.get_coeff(&mono(&[2, 2, 0])), 11.0);
            assert_eq!(x.get_coeff(&mono(&[0, 0, 4])), 17.0);
            assert_eq!(x.to_binary().unwrap(), x_bytes);
            let c = crate::taylor::CD::from_binary(c_bytes).unwrap();
            assert_eq!(c.num_terms(), 4);
            assert_eq!(c.to_binary().unwrap(), c_bytes);
        });
        // Explicit weights all 1 are no weights (COSY's LEW 0).
        with_weighted_daini(vec![1, 1], 2, 2, || {
            let one = crate::taylor::DA::constant(1.0).to_binary().unwrap();
            assert_eq!(one, da_record(COSY_DA, vec![(1, 1.0)], 2, 2));
        });
    }

    /// COSY's READB checks under weights, with its messages (Intel COSY
    /// 10.2, probes fx_daio2_we1..we4.fox): the file has weights and the
    /// program none, or the reverse ("DA WEIGHT IS INCOMPATIBLE"); a weight
    /// differs ("DA WEIGHT MISMATCHES", DA WEIGHT (2) = 1, in the file 2);
    /// another DAINI order ("DAINI SETUP IS INCOMPATIBLE", 3 3 against
    /// 4 3). A trailer with LEW out of 0..1, or LEW disagreeing with the
    /// weights, is not COSY data.
    #[test]
    #[serial_test::serial]
    fn readb_weight_checks() {
        let x = &COSY_W121[..12 + 16 + 8 * 20 + 20 + 20];
        let err = |r: Result<crate::taylor::DA>| format!("{:#}", r.unwrap_err());
        with_daini(4, 3, || {
            let e = err(crate::taylor::DA::from_binary(x));
            assert!(e.contains("DA WEIGHT IS INCOMPATIBLE"), "{e}");
            assert!(e.contains("= 0\n    BINARY DATA: 1"), "{e}");
        });
        with_weighted_daini(vec![1, 1, 2], 4, 3, || {
            let e = err(crate::taylor::DA::from_binary(x));
            assert!(e.contains("DA WEIGHT MISMATCHES"), "{e}");
            assert!(
                e.contains("DA WEIGHT (2) = 1\n    WEIGHT IN BINARY DATA: 2"),
                "{e}"
            );
        });
        with_weighted_daini(vec![1, 2, 1], 3, 3, || {
            let e = err(crate::taylor::DA::from_binary(x));
            assert!(e.contains("DAINI SETUP IS INCOMPATIBLE"), "{e}");
            assert!(e.contains("= 3 3\n    BINARY DATA: 4 3"), "{e}");
        });
        with_weighted_daini(vec![1, 2, 1], 4, 3, || {
            let plain = da_record(COSY_DA, vec![(1, 1.0)], 4, 3);
            let e = err(crate::taylor::DA::from_binary(&plain));
            assert!(e.contains("DA WEIGHT IS INCOMPATIBLE"), "{e}");
            assert!(e.contains("= 1\n    BINARY DATA: 0"), "{e}");
            // The control: the same setup reads.
            assert!(crate::taylor::DA::from_binary(x).is_ok());
        });
        // The LEW word is at byte 8 of the trailer's payload.
        let lew_at = x.len() - 20 - 12 - 4 + 8;
        let mut bad = x.to_vec();
        bad[lew_at] = 2;
        assert!(CosyRecord::from_bytes(&bad).is_err());
        bad[lew_at] = 0;
        assert!(CosyRecord::from_bytes(&bad).is_err());
    }
}
