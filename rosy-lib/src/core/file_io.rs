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
fn scratch_file() -> std::io::Result<(File, Option<std::path::PathBuf>)> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    loop {
        let path = std::env::temp_dir().join(format!(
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
            let (file, path) = scratch_file()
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

/// COSY Infinity real record. 48 bytes, little-endian f64 at offset 36.
/// Same bytes as fmmcpp `binaryOutput`. No length prefix in front.
const COSY_RE_HEADER: [u8; 36] = [
    0x04, 0x00, 0x00, 0x00, 0xCB, 0x10, 0x03, 0x00, 0x04, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00,
    0x01, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x0C, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00,
];
const COSY_RE_TRAILER: [u8; 4] = [0x0C, 0x00, 0x00, 0x00];

fn cosy_re_record(value: f64) -> Vec<u8> {
    let mut rec = Vec::with_capacity(48);
    rec.extend_from_slice(&COSY_RE_HEADER);
    rec.extend_from_slice(&value.to_le_bytes());
    rec.extend_from_slice(&COSY_RE_TRAILER);
    rec
}

fn is_cosy_re_record(data: &[u8]) -> bool {
    data.len() == 48
        && data[..COSY_RE_HEADER.len()] == COSY_RE_HEADER
        && data[44..] == COSY_RE_TRAILER
}

/// Write binary data to a file unit (WRITEB).
pub fn rosy_writeb_to_unit(unit: u64, data: &[u8]) -> Result<()> {
    with_unit(unit, "OPENFB", |handle| {
        // A COSY real is the 48-byte record by itself. A length prefix in front
        // makes fmmcpp reject the file. Strings, vectors, bools, and complexes
        // still get the 8-byte little-endian length.
        if is_cosy_re_record(data) {
            handle.write_bytes(unit, data)
        } else {
            let mut rec = (data.len() as u64).to_le_bytes().to_vec();
            rec.extend_from_slice(data);
            handle.write_bytes(unit, &rec)
        }
    })
}

/// Read binary data from a file unit (READB).
/// Returns the raw bytes.
pub fn rosy_readb_from_unit(unit: u64) -> Result<Vec<u8>> {
    with_unit(unit, "OPENFB", |handle| {
        let head = handle
            .read_exact_bytes(unit, 8)?
            .with_context(|| format!("Failed to read binary header from file on unit {}", unit))?;

        // COSY real: 48-byte record, value at offset 36. Return the whole record
        // so from_binary can pick the double out. Anything else is a length prefix.
        if head == COSY_RE_HEADER[..8] {
            let rest = handle
                .read_exact_bytes(unit, 40)?
                .with_context(|| format!("Failed to read COSY real from file on unit {}", unit))?;
            let mut rec = head;
            rec.extend_from_slice(&rest);
            return Ok(rec);
        }

        let len = u64::from_le_bytes(head.try_into().unwrap()) as usize;
        handle
            .read_exact_bytes(unit, len)?
            .with_context(|| format!("Failed to read binary data from file on unit {}", unit))
    })
}

/// Trait for serializing Rosy types to binary.
pub trait RosyToBinary {
    fn to_binary(&self) -> Vec<u8>;
}

/// Trait for deserializing Rosy types from binary.
pub trait RosyFromBinary: Sized {
    fn from_binary(data: &[u8]) -> Result<Self>;
}

// Binary serialization for RE (f64): COSY 48-byte record, value at offset 36.
impl RosyToBinary for f64 {
    fn to_binary(&self) -> Vec<u8> {
        cosy_re_record(*self)
    }
}

impl RosyFromBinary for f64 {
    fn from_binary(data: &[u8]) -> Result<Self> {
        let bytes = if data.len() >= 48 && data[..8] == COSY_RE_HEADER[..8] {
            &data[36..44]
        } else if data.len() >= 8 {
            // Older Rosy files stored a bare little-endian f64.
            &data[..8]
        } else {
            bail!(
                "Not enough data to deserialize f64: expected 8 bytes, got {}",
                data.len()
            );
        };
        let mut buf = [0u8; 8];
        buf.copy_from_slice(bytes);
        Ok(f64::from_le_bytes(buf))
    }
}

// Binary serialization for String
impl RosyToBinary for String {
    fn to_binary(&self) -> Vec<u8> {
        let mut bytes = (self.len() as u64).to_le_bytes().to_vec();
        bytes.extend(self.as_bytes());
        bytes
    }
}

impl RosyFromBinary for String {
    fn from_binary(data: &[u8]) -> Result<Self> {
        if data.len() < 8 {
            bail!("Not enough data to deserialize String length prefix");
        }
        let mut len_buf = [0u8; 8];
        len_buf.copy_from_slice(&data[..8]);
        let len = u64::from_le_bytes(len_buf) as usize;
        if data.len() < 8 + len {
            bail!("Not enough data to deserialize String body");
        }
        String::from_utf8(data[8..8 + len].to_vec())
            .context("Failed to deserialize String from binary")
    }
}

// Binary serialization for VE (Vec<f64>)
impl RosyToBinary for Vec<f64> {
    fn to_binary(&self) -> Vec<u8> {
        let mut bytes = (self.len() as u64).to_le_bytes().to_vec();
        for val in self {
            bytes.extend(val.to_le_bytes());
        }
        bytes
    }
}

impl RosyFromBinary for Vec<f64> {
    fn from_binary(data: &[u8]) -> Result<Self> {
        if data.len() < 8 {
            bail!("Not enough data to deserialize Vec<f64> length prefix");
        }
        let mut len_buf = [0u8; 8];
        len_buf.copy_from_slice(&data[..8]);
        let len = u64::from_le_bytes(len_buf) as usize;
        let mut result = Vec::with_capacity(len);
        let mut offset = 8;
        for _ in 0..len {
            if offset + 8 > data.len() {
                bail!("Not enough data to deserialize Vec<f64> element");
            }
            let mut buf = [0u8; 8];
            buf.copy_from_slice(&data[offset..offset + 8]);
            result.push(f64::from_le_bytes(buf));
            offset += 8;
        }
        Ok(result)
    }
}

// Binary serialization for bool
impl RosyToBinary for bool {
    fn to_binary(&self) -> Vec<u8> {
        vec![if *self { 1 } else { 0 }]
    }
}

impl RosyFromBinary for bool {
    fn from_binary(data: &[u8]) -> Result<Self> {
        if data.is_empty() {
            bail!("Not enough data to deserialize bool");
        }
        Ok(data[0] != 0)
    }
}

// Binary serialization for CM (Complex64): 8 bytes real + 8 bytes imag (little-endian)
impl RosyToBinary for num_complex::Complex64 {
    fn to_binary(&self) -> Vec<u8> {
        let mut bytes = self.re.to_le_bytes().to_vec();
        bytes.extend(self.im.to_le_bytes());
        bytes
    }
}

impl RosyFromBinary for num_complex::Complex64 {
    fn from_binary(data: &[u8]) -> Result<Self> {
        if data.len() < 16 {
            bail!(
                "Not enough data to deserialize Complex64: expected 16 bytes, got {}",
                data.len()
            );
        }
        let mut re_buf = [0u8; 8];
        let mut im_buf = [0u8; 8];
        re_buf.copy_from_slice(&data[..8]);
        im_buf.copy_from_slice(&data[8..16]);
        Ok(num_complex::Complex64::new(
            f64::from_le_bytes(re_buf),
            f64::from_le_bytes(im_buf),
        ))
    }
}

// Binary serialization for DA (stub — DA binary I/O not yet implemented)
impl RosyToBinary for crate::taylor::DA {
    fn to_binary(&self) -> Vec<u8> {
        panic!("Binary I/O for DA is not yet supported in Rosy. Use DAPRV/DAREV for ASCII DA I/O.")
    }
}

impl RosyFromBinary for crate::taylor::DA {
    fn from_binary(_data: &[u8]) -> Result<Self> {
        bail!("Binary I/O for DA is not yet supported in Rosy. Use DAPRV/DAREV for ASCII DA I/O.")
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
            rosy_writeb_to_unit(192, &v.to_binary()).unwrap();
        }
        rosy_closef(192.0).unwrap();
        rosy_openfb(192.0, &p, "unknown").unwrap();
        rosy_writeb_to_unit(192, &4.0f64.to_binary()).unwrap();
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

    #[serial_test::serial(file_units)]
    #[test]
    fn cosy_real_record_round_trip() {
        let value = -1.25f64;
        let rec = value.to_binary();
        assert_eq!(rec.len(), 48);
        assert_eq!(&rec[..36], &COSY_RE_HEADER);
        assert_eq!(&rec[36..44], &value.to_le_bytes());
        assert_eq!(&rec[44..], &COSY_RE_TRAILER);
        assert_eq!(f64::from_binary(&rec).unwrap(), value);

        let path = std::env::temp_dir().join("rosy-writeb-re.bin");
        let path_s = path.to_str().unwrap();
        let _ = std::fs::remove_file(&path);
        rosy_openfb(190.0, path_s, "replace").unwrap();
        rosy_writeb_to_unit(190, &1.5f64.to_binary()).unwrap();
        rosy_writeb_to_unit(190, &(-2.0f64).to_binary()).unwrap();
        rosy_closef(190.0).unwrap();

        let raw = std::fs::read(&path).unwrap();
        assert_eq!(raw.len(), 96);
        assert_eq!(f64::from_le_bytes(raw[36..44].try_into().unwrap()), 1.5);
        assert_eq!(f64::from_le_bytes(raw[84..92].try_into().unwrap()), -2.0);

        rosy_openfb(190.0, path_s, "old").unwrap();
        assert_eq!(
            f64::from_binary(&rosy_readb_from_unit(190).unwrap()).unwrap(),
            1.5
        );
        assert_eq!(
            f64::from_binary(&rosy_readb_from_unit(190).unwrap()).unwrap(),
            -2.0
        );
        rosy_closef(190.0).unwrap();

        // A vector keeps the length prefix. The construct tests depend on that.
        let vec_path = std::env::temp_dir().join("rosy-writeb-ve.bin");
        let vec_s = vec_path.to_str().unwrap();
        let _ = std::fs::remove_file(&vec_path);
        let values = vec![10.0, 20.0, 30.0];
        rosy_openfb(191.0, vec_s, "replace").unwrap();
        rosy_writeb_to_unit(191, &values.to_binary()).unwrap();
        rosy_closef(191.0).unwrap();
        let vec_raw = std::fs::read(&vec_path).unwrap();
        assert_eq!(u64::from_le_bytes(vec_raw[..8].try_into().unwrap()), 32);
        rosy_openfb(191.0, vec_s, "old").unwrap();
        assert_eq!(
            Vec::<f64>::from_binary(&rosy_readb_from_unit(191).unwrap()).unwrap(),
            values
        );
        rosy_closef(191.0).unwrap();
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&vec_path);
    }
}
