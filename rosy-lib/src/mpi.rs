use anyhow::{Context, Result, bail, ensure};
use bincode::{Decode, Encode, config::Configuration};
use mpi::{
    datatype::{Partition, PartitionMut},
    environment::Universe,
    topology::{Color, SimpleCommunicator},
    traits::*,
};
use std::collections::HashMap;
use std::rc::Rc;

use crate::{CD, DA, RE, RosyValue};
use bincode::de::Decoder;
use bincode::enc::Encoder;
use bincode::error::{DecodeError, EncodeError};
use num_complex::Complex64;

/// The communicators of one PLOOP level, built as COSY builds them
/// (`mpi_foxy.f`, PLOOP): the enclosing group (the world at the outermost
/// level) is cut into `num_groups` contiguous groups of equal size.
struct PloopComms {
    /// This rank's group (COSY's MCOMM).
    group: SimpleCommunicator,
    /// The first rank of every group, in group order (COSY's KCOMM). `None`
    /// on every other rank.
    roots: Option<SimpleCommunicator>,
}

/// One PLOOP this rank is inside.
struct PloopLevel {
    num_groups: i32,
    /// 0-based group index; the PLOOP variable is this plus one.
    group_index: i32,
    /// Ranks per group.
    tasks: i32,
    comms: Rc<PloopComms>,
}

pub struct RosyMPIContext {
    pub universe: Universe,
    pub world: SimpleCommunicator,
    pub size: i32,
    pub rank: i32,
    pub bincode_config: Configuration,
    /// PLOOPs this rank is inside, outermost first.
    levels: Vec<PloopLevel>,
    /// Communicators per nesting path (the group counts from the outermost
    /// PLOOP in), so a PLOOP run every step splits only once, as in COSY.
    comm_cache: HashMap<Vec<i32>, Rc<PloopComms>>,
    /// Per-PLOOP timing, on when `ROSY_MPI_STATS` is set. See [`stats`].
    stats: Option<Box<stats::Stats>>,
    /// This rank's share of the distributed particles (`PS*` intrinsics).
    pub pstore: crate::pstore::ParticleStore,
}

/// Bytes moved and time spent by one ENDPLOOP exchange.
#[derive(Default)]
struct Traffic {
    encode: f64,
    wire: f64,
    decode: f64,
    bytes_out: u64,
    bytes_in: u64,
}

/// An ENDPLOOP output seen as one slot per group: slot `g` is everything
/// group `g` computes (the last, rank-axis index equal to `g`).
trait Slots {
    fn encode_slot(&self, g: usize, cfg: Configuration) -> Result<Vec<u8>>;
    fn decode_slot(&mut self, g: usize, bytes: &[u8], cfg: Configuration) -> Result<()>;
    fn encode_all(&self, cfg: Configuration) -> Result<Vec<u8>>;
    fn decode_all(&mut self, bytes: &[u8], cfg: Configuration) -> Result<()>;
}

/// A 1-D output: slot `g` is element `g`.
impl<T> Slots for Vec<T>
where
    T: Encode + Decode<()> + Clone,
{
    fn encode_slot(&self, g: usize, cfg: Configuration) -> Result<Vec<u8>> {
        bincode::encode_to_vec(&self[g], cfg).context("Failed to serialize a PLOOP value")
    }
    fn decode_slot(&mut self, g: usize, bytes: &[u8], cfg: Configuration) -> Result<()> {
        let (v, _): (T, _) =
            bincode::decode_from_slice(bytes, cfg).context("Failed to deserialize a PLOOP value")?;
        self[g] = v;
        Ok(())
    }
    fn encode_all(&self, cfg: Configuration) -> Result<Vec<u8>> {
        bincode::encode_to_vec(self, cfg).context("Failed to serialize a PLOOP array")
    }
    fn decode_all(&mut self, bytes: &[u8], cfg: Configuration) -> Result<()> {
        let (v, _): (Vec<T>, _) =
            bincode::decode_from_slice(bytes, cfg).context("Failed to deserialize a PLOOP array")?;
        *self = v;
        Ok(())
    }
}

/// Rows of a 2-D output (a chunk of them): slot `g` is column `g` of every row.
struct Columns<'a, T>(&'a mut [Vec<T>]);

impl<T> Slots for Columns<'_, T>
where
    T: Encode + Decode<()> + Clone,
{
    fn encode_slot(&self, g: usize, cfg: Configuration) -> Result<Vec<u8>> {
        let col: Vec<&T> = self.0.iter().map(|row| &row[g]).collect();
        bincode::encode_to_vec(&col, cfg).context("Failed to serialize a PLOOP column")
    }
    fn decode_slot(&mut self, g: usize, bytes: &[u8], cfg: Configuration) -> Result<()> {
        let (col, _): (Vec<T>, _) =
            bincode::decode_from_slice(bytes, cfg).context("Failed to deserialize a PLOOP column")?;
        ensure!(
            col.len() == self.0.len(),
            "PLOOP gather row count {} != {}",
            col.len(),
            self.0.len()
        );
        for (row, v) in self.0.iter_mut().zip(col) {
            row[g] = v;
        }
        Ok(())
    }
    fn encode_all(&self, cfg: Configuration) -> Result<Vec<u8>> {
        bincode::encode_to_vec(&*self.0, cfg).context("Failed to serialize PLOOP rows")
    }
    fn decode_all(&mut self, bytes: &[u8], cfg: Configuration) -> Result<()> {
        let (rows, _): (Vec<Vec<T>>, _) =
            bincode::decode_from_slice(bytes, cfg).context("Failed to deserialize PLOOP rows")?;
        ensure!(
            rows.len() == self.0.len(),
            "PLOOP broadcast row count {} != {}",
            rows.len(),
            self.0.len()
        );
        for (dst, src) in self.0.iter_mut().zip(rows) {
            *dst = src;
        }
        Ok(())
    }
}

fn count_of(n: usize) -> Result<mpi::Count> {
    mpi::Count::try_from(n).context("PLOOP message is over 2GB; it must be split")
}

/// Exclusive prefix sums of `counts`.
fn displacements(counts: &[mpi::Count]) -> Result<Vec<mpi::Count>> {
    let mut displs = Vec::with_capacity(counts.len());
    let mut total: i64 = 0;
    for &c in counts {
        displs.push(count_of(total as usize)?);
        total += c as i64;
    }
    count_of(total as usize)?;
    Ok(displs)
}

/// Every rank's `payload`, concatenated in rank order, with per-rank byte
/// counts and offsets: one count allgather plus one `MPI_Allgatherv`.
fn allgather_bytes(
    comm: &SimpleCommunicator,
    payload: &[u8],
) -> Result<(Vec<u8>, Vec<mpi::Count>, Vec<mpi::Count>)> {
    let mine = count_of(payload.len())?;
    let counts = crate::mpi_buffers::all_gather_one(comm, &mine);
    let displs = displacements(&counts)?;
    let total: usize = counts.iter().map(|&c| c as usize).sum();
    // Kept buffers (see `mpi_buffers`): this runs at every ENDPLOOP. A spare
    // byte each keeps them off dangling pointers when nothing is sent.
    let recv = crate::mpi_buffers::with_arena(|arena: &mut crate::mpi_buffers::Arena<u8>| {
        crate::mpi_buffers::clear_for(&mut arena.send, payload.len() + 1);
        arena.send.extend_from_slice(payload);
        arena.send.push(0);
        crate::mpi_buffers::refill(&mut arena.recv, total + 1);
        {
            let mut partition =
                PartitionMut::new(&mut arena.recv[..total], &counts[..], &displs[..]);
            comm.all_gather_varcount_into(&arena.send[..payload.len()], &mut partition);
        }
        arena.recv[..total].to_vec()
    });
    Ok((recv, counts, displs))
}

/// Broadcast `bytes` from rank 0 of `comm`; returns them on every rank.
fn broadcast_bytes(comm: &SimpleCommunicator, bytes: Vec<u8>) -> Result<Vec<u8>> {
    let root = comm.process_at_rank(0);
    let mut len = bytes.len() as u64;
    root.broadcast_into(&mut len);
    let mut buf = if comm.rank() == 0 { bytes } else { vec![0u8; len as usize] };
    root.broadcast_into(&mut buf[..]);
    Ok(buf)
}

fn slice_of(counts: &[mpi::Count], displs: &[mpi::Count], r: usize) -> std::ops::Range<usize> {
    let start = displs[r] as usize;
    start..start + counts[r] as usize
}

/// One ENDPLOOP exchange of `slots`, by COSY's communication option
/// (`mpi_foxy.f`, ENDPLOOP; group roots exchange over `roots`, then the
/// odd options broadcast inside each group over `group`):
///
/// - 1/2: every root gets every group's slot (allgather); 1 then
///   broadcasts the whole array from each root to its group.
/// - 3/4: the first group's root gets every slot (gather); 3 then
///   broadcasts the whole array inside the first group.
/// - 5/6: the first group's root sends slot `g` to the root of group `g`
///   (scatter); 5 then broadcasts that slot inside each group.
/// - 7/8: the first group's slot goes to every root, which also copies it
///   into its own slot; 7 then broadcasts that slot inside each group.
///
/// With one group the roots exchange nothing; with one rank per group there
/// is no broadcast.
fn exchange<S: Slots>(
    slots: &mut S,
    option: u8,
    level: &PloopLevel,
    cfg: Configuration,
) -> Result<Traffic> {
    let mut t = Traffic::default();
    let g = level.group_index as usize;
    let n = level.num_groups as usize;
    let comms = &level.comms;
    let across = n > 1;
    let within = level.tasks > 1;

    let timed = |t: &mut Traffic, f: &mut dyn FnMut() -> Result<()>| -> Result<()> {
        let at = std::time::Instant::now();
        f()?;
        t.wire += at.elapsed().as_secs_f64();
        Ok(())
    };

    match option {
        1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 => {}
        _ => bail!(
            "invalid PLOOP communication option {option}; COSY's ENDPLOOP options are 1 to 8"
        ),
    }

    if let (true, Some(roots)) = (across, comms.roots.as_ref()) {
        let at = std::time::Instant::now();
        match option {
            1 | 2 => {
                let mine = slots.encode_slot(g, cfg)?;
                t.bytes_out += mine.len() as u64;
                t.encode += at.elapsed().as_secs_f64();
                let mut got = None;
                timed(&mut t, &mut || {
                    got = Some(allgather_bytes(roots, &mine)?);
                    Ok(())
                })?;
                let (recv, counts, displs) = got.unwrap();
                t.bytes_in += recv.len() as u64;
                let at = std::time::Instant::now();
                for r in (0..n).filter(|&r| r != g) {
                    slots.decode_slot(r, &recv[slice_of(&counts, &displs, r)], cfg)?;
                }
                t.decode += at.elapsed().as_secs_f64();
            }
            3 | 4 => {
                let mine = slots.encode_slot(g, cfg)?;
                t.bytes_out += mine.len() as u64;
                let root = roots.process_at_rank(0);
                let count = count_of(mine.len())?;
                if roots.rank() == 0 {
                    let mut counts = vec![0 as mpi::Count; n];
                    root.gather_into_root(&count, &mut counts[..]);
                    let displs = displacements(&counts)?;
                    let mut recv = vec![0u8; counts.iter().map(|&c| c as usize).sum()];
                    {
                        let mut part = PartitionMut::new(&mut recv[..], &counts[..], &displs[..]);
                        root.gather_varcount_into_root(&mine[..], &mut part);
                    }
                    t.bytes_in += recv.len() as u64;
                    for r in 1..n {
                        slots.decode_slot(r, &recv[slice_of(&counts, &displs, r)], cfg)?;
                    }
                } else {
                    root.gather_into(&count);
                    root.gather_varcount_into(&mine[..]);
                }
                t.wire += at.elapsed().as_secs_f64();
            }
            5 | 6 => {
                let root = roots.process_at_rank(0);
                if roots.rank() == 0 {
                    let parts: Vec<Vec<u8>> =
                        (0..n).map(|r| slots.encode_slot(r, cfg)).collect::<Result<_>>()?;
                    let counts: Vec<mpi::Count> =
                        parts.iter().map(|p| count_of(p.len())).collect::<Result<_>>()?;
                    let displs = displacements(&counts)?;
                    let flat: Vec<u8> = parts.concat();
                    t.bytes_out += flat.len() as u64;
                    let mut mine_count: mpi::Count = 0;
                    root.scatter_into_root(&counts[..], &mut mine_count);
                    let mut mine = vec![0u8; mine_count as usize];
                    let part = Partition::new(&flat[..], &counts[..], &displs[..]);
                    root.scatter_varcount_into_root(&part, &mut mine[..]);
                } else {
                    let mut mine_count: mpi::Count = 0;
                    root.scatter_into(&mut mine_count);
                    let mut mine = vec![0u8; mine_count as usize];
                    root.scatter_varcount_into(&mut mine[..]);
                    t.bytes_in += mine.len() as u64;
                    slots.decode_slot(g, &mine, cfg)?;
                }
                t.wire += at.elapsed().as_secs_f64();
            }
            _ => {
                // 7/8: the first group's slot to every root, into slot 0
                // and the root's own slot.
                let first = if roots.rank() == 0 {
                    slots.encode_slot(0, cfg)?
                } else {
                    Vec::new()
                };
                let got = broadcast_bytes(roots, first)?;
                t.bytes_in += got.len() as u64;
                if roots.rank() != 0 {
                    slots.decode_slot(0, &got, cfg)?;
                }
                if g != 0 {
                    slots.decode_slot(g, &got, cfg)?;
                }
                t.wire += at.elapsed().as_secs_f64();
            }
        }
    }

    // Inside each group, from its root (COSY's MCOMM broadcasts).
    if within {
        let at = std::time::Instant::now();
        let group = &comms.group;
        let is_root = group.rank() == 0;
        match option {
            1 => {
                let all = if is_root { slots.encode_all(cfg)? } else { Vec::new() };
                let got = broadcast_bytes(group, all)?;
                if !is_root {
                    slots.decode_all(&got, cfg)?;
                }
            }
            3 if g == 0 => {
                let all = if is_root { slots.encode_all(cfg)? } else { Vec::new() };
                let got = broadcast_bytes(group, all)?;
                if !is_root {
                    slots.decode_all(&got, cfg)?;
                }
            }
            5 | 7 => {
                let own = if is_root { slots.encode_slot(g, cfg)? } else { Vec::new() };
                let got = broadcast_bytes(group, own)?;
                if !is_root {
                    slots.decode_slot(g, &got, cfg)?;
                }
            }
            _ => {}
        }
        t.wire += at.elapsed().as_secs_f64();
    }
    Ok(t)
}

impl RosyMPIContext {
    pub fn new() -> Result<Self> {
        let universe = mpi::initialize().context("Failed to initialize MPI")?;
        let world = universe.world();
        Ok(RosyMPIContext {
            universe,
            size: world.size(),
            rank: world.rank(),
            world,
            bincode_config: bincode::config::standard(),
            levels: Vec::new(),
            comm_cache: HashMap::new(),
            stats: stats::Stats::from_env(),
            pstore: Default::default(),
        })
    }

    /// The communicator the current PLOOP was cut from: the enclosing
    /// group, or the world outside any PLOOP.
    fn enclosing(&self) -> &SimpleCommunicator {
        match self.levels.last() {
            Some(level) => &level.comms.group,
            None => &self.world,
        }
    }

    /// `PLOOP I start end`: split the enclosing group into `end` groups and
    /// return this rank's loop index (its group number, from 1). Checks what
    /// COSY checks: the index starts at 1, `end` is an integer, and the
    /// enclosing group's processes split evenly into `end` groups (so a
    /// single process can run only `PLOOP I 1 1`). `line` labels the stats.
    pub fn ploop_enter(&mut self, start: RE, end: RE, line: u32) -> Result<RE> {
        // Another rank may read what this one wrote before the PLOOP.
        let _ = crate::core::file_io::rosy_flush_all_files();
        ensure!(
            start == 1.0,
            "PLOOP index must start from 1 (got {start}), as in COSY"
        );
        ensure!(
            end.fract() == 0.0 && end.is_finite(),
            "PLOOP end must be an integer (got {end}), as in COSY"
        );
        let parent_size = self.enclosing().size();
        let parent_rank = self.enclosing().rank();
        let n = end as i64;
        ensure!(
            n >= 1 && n <= parent_size as i64 && parent_size as i64 % n == 0,
            "PLOOP end {end} is out of the allowed range: the {parent_size} process(es) of the \
             enclosing group must split evenly into {end} group(s)"
        );
        let n = n as i32;
        let tasks = parent_size / n;
        let group_index = parent_rank / tasks;

        let mut key: Vec<i32> = self.levels.iter().map(|l| l.num_groups).collect();
        key.push(n);
        let comms = match self.comm_cache.get(&key) {
            Some(c) => c.clone(),
            None => {
                let parent = match self.levels.last() {
                    Some(level) => &level.comms.group,
                    None => &self.world,
                };
                let group = parent
                    .split_by_color(Color::with_value(group_index))
                    .context("PLOOP: splitting the enclosing group failed")?;
                let roots_color = if parent_rank % tasks == 0 {
                    Color::with_value(0)
                } else {
                    Color::undefined()
                };
                let roots = parent.split_by_color(roots_color);
                let c = Rc::new(PloopComms { group, roots });
                self.comm_cache.insert(key, c.clone());
                c
            }
        };
        self.levels.push(PloopLevel {
            num_groups: n,
            group_index,
            tasks,
            comms,
        });
        if let Some(stats) = self.stats.as_mut() {
            stats.enter(line);
        }
        Ok((group_index + 1) as RE)
    }

    pub fn ploop_exit(&mut self) {
        let _ = crate::core::file_io::rosy_flush_all_files();
        self.levels.pop();
        if let Some(stats) = self.stats.as_mut() {
            stats.exit();
        }
    }

    /// The PLOOP body is done and its gather is about to start. With stats
    /// on, a barrier over the PLOOP's processes first separates "waiting for
    /// the slowest rank" from the cost of the exchange itself.
    fn stats_gather_begin(&mut self) {
        if self.stats.as_ref().is_some_and(|s| s.needs_body_end()) {
            let t = std::time::Instant::now();
            let parent = match self.levels.len() {
                0 | 1 => &self.world,
                k => &self.levels[k - 2].comms.group,
            };
            parent.barrier();
            if let Some(stats) = self.stats.as_mut() {
                stats.body_end(t);
            }
        }
    }

    fn stats_add(&mut self, t: Traffic) {
        if let Some(frame) = self.stats.as_mut().and_then(|s| s.top()) {
            frame.encode += t.encode;
            frame.wire += t.wire;
            frame.decode += t.decode;
            frame.bytes_out += t.bytes_out;
            frame.bytes_in += t.bytes_in;
        }
    }

    /// COSY `PROOT`: 1 on the first process of the current group, 0
    /// elsewhere. Outside any PLOOP the group is the whole world.
    pub fn proot(&self) -> RE {
        let rank = match self.levels.last() {
            Some(level) => level.comms.group.rank(),
            None => self.rank,
        };
        if rank == 0 { 1.0 } else { 0.0 }
    }

    /// The innermost PLOOP, which an ENDPLOOP gathers for.
    fn current_level(&self) -> Result<&PloopLevel> {
        self.levels
            .last()
            .context("ENDPLOOP outside a PLOOP")
    }

    /// The communicator of the processes running the innermost PLOOP.
    fn ploop_parent(&self) -> &SimpleCommunicator {
        match self.levels.len() {
            0 | 1 => &self.world,
            k => &self.levels[k - 2].comms.group,
        }
    }

    /// ENDPLOOP of a 1-D array (or VE): element `g` is group `g`'s. See
    /// [`exchange`] for what each communication option does.
    pub fn coordinate<T: Encode + Decode<()> + std::fmt::Debug + Default + Clone>(
        &mut self,
        value: &mut Vec<T>,
        communication_standard: u8,
        _num_groups: &mut RE,
    ) -> Result<()> {
        self.stats_gather_begin();
        let n = self.current_level()?.num_groups as usize;
        // COSY: "THE LAST DIMENSION OF A PLOOP VARIABLE MUST BE GREATER
        // THAN OR EQUAL TO THE LENGTH OF PLOOP". An array sized from a
        // variable that was still 0 when it was declared (`(RE NP) X` before
        // PNPRO NP) is empty, and grows here.
        ensure!(
            value.is_empty() || value.len() >= n,
            "ENDPLOOP: the last dimension of a PLOOP variable ({}) must be at least the \
             length of the PLOOP ({n}), as in COSY",
            value.len()
        );
        if value.len() < n {
            value.resize_with(n, T::default);
        }
        let cfg = self.bincode_config;
        let t = exchange(value, communication_standard, self.current_level()?, cfg)?;
        self.stats_add(t);
        Ok(())
    }

    /// ENDPLOOP of a 2-D array: column `g` of every row is group `g`'s.
    /// Rows go in chunks so one message stays far below MPI's 2GB limit.
    pub fn coordinate_rows<T>(
        &mut self,
        rows: &mut Vec<Vec<T>>,
        communication_standard: u8,
        _num_groups: &mut RE,
    ) -> Result<()>
    where
        T: Encode + Decode<()> + std::fmt::Debug + Default + Clone,
    {
        self.stats_gather_begin();
        let n = self.current_level()?.num_groups as usize;
        let count = self.sync_extent(rows.len())?;
        rows.resize_with(count, Vec::new);
        let local_max = rows.iter().map(|r| r.len()).max().unwrap_or(0);
        let width = self.sync_extent(local_max)?;
        ensure!(
            width == 0 || width >= n,
            "ENDPLOOP: the last dimension of a PLOOP variable ({width}) must be at least the \
             length of the PLOOP ({n}), as in COSY"
        );
        let need = width.max(n);
        for row in rows.iter_mut() {
            if row.len() < need {
                row.resize_with(need, T::default);
            }
        }
        const CHUNK: usize = 4096;
        let cfg = self.bincode_config;
        for chunk in rows.chunks_mut(CHUNK) {
            let mut cols = Columns(chunk);
            let t = exchange(&mut cols, communication_standard, self.current_level()?, cfg)?;
            self.stats_add(t);
        }
        Ok(())
    }

    /// ENDPLOOP of a 3-D array: one 2-D exchange per plane.
    pub fn coordinate_grid<T>(
        &mut self,
        grid: &mut Vec<Vec<Vec<T>>>,
        communication_standard: u8,
        num_groups: &mut RE,
    ) -> Result<()>
    where
        T: Encode + Decode<()> + std::fmt::Debug + Default + Clone,
    {
        let n0 = self.sync_extent(grid.len())?;
        grid.resize_with(n0, Vec::new);
        let n1_local = grid.iter().map(|plane| plane.len()).max().unwrap_or(0);
        let n1 = self.sync_extent(n1_local)?;
        for plane in grid.iter_mut() {
            plane.resize_with(n1, Vec::new);
        }
        for plane in grid.iter_mut() {
            self.coordinate_rows(plane, communication_standard, num_groups)?;
        }
        Ok(())
    }

    /// ENDPLOOP of an untyped variable: a formal argument of a COSY
    /// procedure, or any variable on the dynamic path. Its rank is known
    /// only at run time: a vector or 1-D array of cells is gathered as
    /// [`coordinate`](Self::coordinate) does, an array of rows (2-D) or of
    /// planes (3-D) as [`coordinate_rows`](Self::coordinate_rows) and
    /// [`coordinate_grid`](Self::coordinate_grid) do. A single value is
    /// not exchanged.
    pub fn coordinate_any(
        &mut self,
        value: &mut RosyValue,
        communication_standard: u8,
        num_groups: &mut RE,
    ) -> Result<()> {
        // Every process must run the same exchanges, so they agree on the
        // rank first. COSY's arrays have the same shape on every process.
        let local = value.endploop_rank();
        let rank = self.sync_extent(local)?;
        ensure!(
            local == rank || matches!(value, RosyValue::Arr(c) if c.is_empty()),
            "ENDPLOOP: the PLOOP variable is a {local}-D array here but {rank}-D on another process"
        );
        match (value, rank) {
            (RosyValue::VE(v), _) => self.coordinate(v, communication_standard, num_groups),
            (RosyValue::Arr(cells), 1) => self.coordinate(cells, communication_standard, num_groups),
            (RosyValue::Arr(cells), 2) => {
                let mut rows = take_rows(cells)?;
                self.coordinate_rows(&mut rows, communication_standard, num_groups)?;
                *cells = rows.into_iter().map(RosyValue::Arr).collect();
                Ok(())
            }
            (RosyValue::Arr(cells), 3) => {
                let mut grid = take_rows(cells)?
                    .into_iter()
                    .map(|mut plane| take_rows(&mut plane))
                    .collect::<Result<Vec<_>>>()?;
                self.coordinate_grid(&mut grid, communication_standard, num_groups)?;
                *cells = grid
                    .into_iter()
                    .map(|plane| RosyValue::Arr(plane.into_iter().map(RosyValue::Arr).collect()))
                    .collect();
                Ok(())
            }
            (RosyValue::Arr(_), _) => {
                bail!("ENDPLOOP: a {rank}-D array can't be gathered (up to 3-D)")
            }
            // COSY 10.2 leaves a single value alone: every process keeps
            // its own, for one group or several (checked on 1-4 ranks).
            _ => Ok(()),
        }
    }

    /// Every process running the current PLOOP must agree on how many
    /// exchanges an ENDPLOOP runs. COSY arrays are a fixed rectangle; a Rosy
    /// `Vec` only grows to the highest index that rank wrote. Returns the
    /// maximum length over those processes.
    pub fn sync_extent(&self, len: usize) -> Result<usize> {
        use mpi::collective::SystemOperation;
        let local = len as i32;
        let mut global = 0i32;
        self.ploop_parent()
            .all_reduce_into(&local, &mut global, SystemOperation::max());
        Ok(global.max(0) as usize)
    }
}

/// The rows of an untyped 2-D array, moved out of their cells.
fn take_rows(cells: &mut [RosyValue]) -> Result<Vec<Vec<RosyValue>>> {
    cells
        .iter_mut()
        .map(|cell| match std::mem::take(cell) {
            RosyValue::Arr(row) => Ok(row),
            other => bail!(
                "ENDPLOOP: a row of the PLOOP variable holds {}, not an array",
                other.kind_name()
            ),
        })
        .collect()
}

impl Drop for RosyMPIContext {
    /// Print the `ROSY_MPI_STATS` report, then free the PLOOP
    /// communicators. This runs before the fields drop, so MPI is still up;
    /// `universe` is the first field and finalizes MPI when it drops, after
    /// which freeing a communicator aborts the job.
    fn drop(&mut self) {
        self.report_stats();
        self.levels.clear();
        self.comm_cache.clear();
    }
}

impl RosyMPIContext {
    fn report_stats(&mut self) {
        let Some(stats) = self.stats.take() else {
            return;
        };
        if std::thread::panicking() {
            return;
        }
        // Time inside each particle-store intrinsic, mean and max over ranks.
        let mut store_report = String::new();
        if !self.pstore.call_seconds.is_empty() {
            let mine = self.pstore.call_seconds.clone();
            let mut total = vec![0.0f64; mine.len()];
            let mut most = vec![0.0f64; mine.len()];
            self.world.all_reduce_into(&mine[..], &mut total[..], mpi::collective::SystemOperation::sum());
            self.world.all_reduce_into(&mine[..], &mut most[..], mpi::collective::SystemOperation::max());
            store_report.push_str("seconds inside each particle-store call (mean over ranks, [max]):\n");
            let names = crate::pstore::PS_INTRINSICS.iter().map(|(n, _)| *n).chain(crate::pstore::BUILD_PARTS.iter().copied());
            for (at, name) in names.enumerate() {
                if most[at] > 0.0005 {
                    store_report.push_str(&format!("  {name:<28} {:>10.3} {:>10.3}\n", total[at] / self.size as f64, most[at]));
                }
            }
        }
        let calls = crate::core::coulsum::COULSUM_CALLS.load(std::sync::atomic::Ordering::Relaxed);
        if calls > 0 {
            let slow = crate::core::coulsum::COULSUM_BY_OPERATORS.load(std::sync::atomic::Ordering::Relaxed);
            store_report.push_str(&format!("COULSUM on the first rank: {calls} calls, {slow} answered by the series operators\n"));
        }
        let payload = stats.encode();
        let bytes: Vec<u8> = payload.iter().flat_map(|v| v.to_le_bytes()).collect();
        let Ok((recv, counts, displs)) = allgather_bytes(&self.world, &bytes) else {
            return;
        };
        if self.rank != 0 {
            return;
        }
        let per_rank: Vec<Vec<f64>> = (0..self.size as usize)
            .map(|r| {
                let start = displs[r] as usize;
                let end = start + counts[r] as usize;
                recv[start..end]
                    .chunks_exact(8)
                    .map(|c| f64::from_le_bytes(c.try_into().unwrap()))
                    .collect()
            })
            .collect();
        let mut report = stats::report(&per_rank);
        report.push_str(&store_report);
        match stats.sink.as_deref() {
            Some(path) => {
                if let Err(e) = std::fs::write(path, &report) {
                    eprintln!("ROSY_MPI_STATS: cannot write {path}: {e}");
                    eprint!("{report}");
                }
            }
            None => eprint!("{report}"),
        }
    }
}

/// Opt-in timing of every PLOOP, for finding work that does not shrink as
/// ranks are added.
///
/// Set `ROSY_MPI_STATS=1` to print the report to stderr at exit, or to a
/// path to write it there. Each PLOOP site (keyed by source line) reports
/// its body time, the wait for the slowest rank, and the gather split into
/// encode, wire and decode. Serial code between two top-level PLOOPs is
/// reported per `previous line -> next line` pair. A body whose time stays
/// flat when the rank count doubles is replicated work, not parallel work.
mod stats {
    use std::collections::BTreeMap;
    use std::time::Instant;

    /// One PLOOP in progress.
    pub struct Frame {
        line: u32,
        enter: Instant,
        body_end: Option<Instant>,
        gather_start: Option<Instant>,
        pub encode: f64,
        pub wire: f64,
        pub decode: f64,
        pub bytes_out: u64,
        pub bytes_in: u64,
    }

    #[derive(Default, Clone, Copy)]
    struct Site {
        calls: f64,
        body: f64,
        wait: f64,
        gather: f64,
        encode: f64,
        wire: f64,
        decode: f64,
        bytes_out: f64,
        bytes_in: f64,
    }
    const SITE_FIELDS: usize = 9;

    pub struct Stats {
        start: Instant,
        sites: BTreeMap<u32, Site>,
        /// Serial time between top-level PLOOPs: `(previous, next)` lines.
        gaps: BTreeMap<(u32, u32), (f64, f64)>,
        stack: Vec<Frame>,
        last_exit: (u32, Instant),
        /// Report path. `None` prints to stderr.
        pub sink: Option<String>,
    }

    impl Stats {
        pub fn from_env() -> Option<Box<Stats>> {
            let value = std::env::var("ROSY_MPI_STATS").ok()?;
            let value = value.trim();
            if value.is_empty() || value == "0" {
                return None;
            }
            let sink = match value {
                "1" | "true" | "stderr" => None,
                path => Some(path.to_string()),
            };
            let now = Instant::now();
            Some(Box::new(Stats {
                start: now,
                sites: BTreeMap::new(),
                gaps: BTreeMap::new(),
                stack: Vec::new(),
                last_exit: (0, now),
                sink,
            }))
        }

        pub fn enter(&mut self, line: u32) {
            let now = Instant::now();
            if self.stack.is_empty() {
                let (prev, at) = self.last_exit;
                let gap = self.gaps.entry((prev, line)).or_default();
                gap.0 += 1.0;
                gap.1 += now.duration_since(at).as_secs_f64();
            }
            self.stack.push(Frame {
                line,
                enter: now,
                body_end: None,
                gather_start: None,
                encode: 0.0,
                wire: 0.0,
                decode: 0.0,
                bytes_out: 0,
                bytes_in: 0,
            });
        }

        pub fn top(&mut self) -> Option<&mut Frame> {
            self.stack.last_mut()
        }

        /// True until the innermost PLOOP's first gather call.
        pub fn needs_body_end(&self) -> bool {
            self.stack.last().is_some_and(|f| f.body_end.is_none())
        }

        /// `at` is when the body finished. Now is when every rank has.
        pub fn body_end(&mut self, at: Instant) {
            if let Some(frame) = self.stack.last_mut() {
                frame.body_end = Some(at);
                frame.gather_start = Some(Instant::now());
            }
        }

        pub fn exit(&mut self) {
            let now = Instant::now();
            let Some(frame) = self.stack.pop() else {
                return;
            };
            let body_end = frame.body_end.unwrap_or(now);
            let gather_start = frame.gather_start.unwrap_or(now);
            let site = self.sites.entry(frame.line).or_default();
            site.calls += 1.0;
            site.body += body_end.duration_since(frame.enter).as_secs_f64();
            site.wait += gather_start.duration_since(body_end).as_secs_f64();
            site.gather += now.duration_since(gather_start).as_secs_f64();
            site.encode += frame.encode;
            site.wire += frame.wire;
            site.decode += frame.decode;
            site.bytes_out += frame.bytes_out as f64;
            site.bytes_in += frame.bytes_in as f64;
            if self.stack.is_empty() {
                self.last_exit = (frame.line, now);
            }
        }

        /// Flat form for the report gather: wall, sites, then gaps.
        pub fn encode(&self) -> Vec<f64> {
            let mut out = vec![
                self.start.elapsed().as_secs_f64(),
                self.sites.len() as f64,
                self.gaps.len() as f64,
            ];
            for (line, s) in &self.sites {
                out.extend([
                    *line as f64,
                    s.calls,
                    s.body,
                    s.wait,
                    s.gather,
                    s.encode,
                    s.wire,
                    s.decode,
                    s.bytes_out,
                    s.bytes_in,
                ]);
            }
            for ((prev, next), (count, secs)) in &self.gaps {
                out.extend([*prev as f64, *next as f64, *count, *secs]);
            }
            out
        }
    }

    /// Mean, min and max of one quantity across ranks.
    #[derive(Default, Clone, Copy)]
    struct Spread {
        sum: f64,
        min: f64,
        max: f64,
        n: f64,
    }
    impl Spread {
        fn add(&mut self, v: f64) {
            if self.n == 0.0 {
                self.min = v;
                self.max = v;
            } else {
                self.min = self.min.min(v);
                self.max = self.max.max(v);
            }
            self.sum += v;
            self.n += 1.0;
        }
        fn mean(&self) -> f64 {
            if self.n == 0.0 { 0.0 } else { self.sum / self.n }
        }
    }

    pub fn report(per_rank: &[Vec<f64>]) -> String {
        use std::fmt::Write;
        let ranks = per_rank.len();
        let mut wall = Spread::default();
        let mut sites: BTreeMap<u32, [Spread; SITE_FIELDS]> = BTreeMap::new();
        let mut gaps: BTreeMap<(u32, u32), [Spread; 2]> = BTreeMap::new();
        for data in per_rank {
            if data.len() < 3 {
                continue;
            }
            wall.add(data[0]);
            let (n_sites, n_gaps) = (data[1] as usize, data[2] as usize);
            let mut at = 3;
            for _ in 0..n_sites {
                let Some(row) = data.get(at..at + 1 + SITE_FIELDS) else {
                    break;
                };
                let entry = sites.entry(row[0] as u32).or_default();
                for (spread, v) in entry.iter_mut().zip(&row[1..]) {
                    spread.add(*v);
                }
                at += 1 + SITE_FIELDS;
            }
            for _ in 0..n_gaps {
                let Some(row) = data.get(at..at + 4) else {
                    break;
                };
                let entry = gaps.entry((row[0] as u32, row[1] as u32)).or_default();
                entry[0].add(row[2]);
                entry[1].add(row[3]);
                at += 4;
            }
        }
        let mut out = String::new();
        let _ = writeln!(
            out,
            "[rosy mpi stats] ranks={ranks} wall={:.2}s (seconds are per-rank means; max over ranks in brackets)",
            wall.mean()
        );
        let _ = writeln!(
            out,
            "{:>6} {:>7} {:>10} {:>10} {:>9} {:>9} {:>8} {:>8} {:>8} {:>12} {:>12}",
            "line", "calls", "body", "[max]", "wait", "gather", "encode", "wire", "decode", "sent/call", "recv/call"
        );
        let (mut body, mut wait, mut gather) = (0.0, 0.0, 0.0);
        for (line, s) in &sites {
            let calls = s[0].mean().max(1.0);
            let _ = writeln!(
                out,
                "{:>6} {:>7} {:>10.3} {:>10.3} {:>9.3} {:>9.3} {:>8.3} {:>8.3} {:>8.3} {:>12} {:>12}",
                line,
                s[0].mean() as u64,
                s[1].mean(),
                s[1].max,
                s[2].mean(),
                s[3].mean(),
                s[4].mean(),
                s[5].mean(),
                s[6].mean(),
                bytes(s[7].mean() / calls),
                bytes(s[8].mean() / calls),
            );
            body += s[1].mean();
            wait += s[2].mean();
            gather += s[3].mean();
        }
        let _ = writeln!(out, "serial code between top-level PLOOPs (previous line -> next line):");
        let _ = writeln!(out, "{:>6} {:>6} {:>7} {:>10} {:>10}", "from", "to", "count", "seconds", "[max]");
        let mut serial = 0.0;
        for ((prev, next), s) in &gaps {
            let _ = writeln!(
                out,
                "{:>6} {:>6} {:>7} {:>10.3} {:>10.3}",
                prev,
                next,
                s[0].mean() as u64,
                s[1].mean(),
                s[1].max
            );
            serial += s[1].mean();
        }
        let _ = writeln!(
            out,
            "totals: ploop bodies {body:.2}s, waiting on slowest rank {wait:.2}s, gathers {gather:.2}s, between ploops {serial:.2}s"
        );
        out
    }

    fn bytes(v: f64) -> String {
        if v >= 1e9 {
            format!("{:.2} GB", v / 1e9)
        } else if v >= 1e6 {
            format!("{:.2} MB", v / 1e6)
        } else if v >= 1e3 {
            format!("{:.1} KB", v / 1e3)
        } else {
            format!("{v:.0} B")
        }
    }
}

impl Encode for DA {
    fn encode<E: Encoder>(&self, encoder: &mut E) -> Result<(), EncodeError> {
        self.coeffs.encode(encoder)?;
        self.nonzero.encode(encoder)
    }
}

impl<C> Decode<C> for DA {
    fn decode<D: Decoder<Context = C>>(decoder: &mut D) -> Result<Self, DecodeError> {
        // Computed under another rank's DANOT and DAEPS: COSY's copy checks it.
        crate::taylor::config::note_raw_series();
        Ok(Self {
            coeffs: Decode::decode(decoder)?,
            nonzero: Decode::decode(decoder)?,
        })
    }
}

impl Encode for CD {
    fn encode<E: Encoder>(&self, encoder: &mut E) -> Result<(), EncodeError> {
        self.nonzero.encode(encoder)?;
        (self.coeffs.len() as u64).encode(encoder)?;
        for c in &self.coeffs {
            c.re.encode(encoder)?;
            c.im.encode(encoder)?;
        }
        Ok(())
    }
}

impl<C> Decode<C> for CD {
    fn decode<D: Decoder<Context = C>>(decoder: &mut D) -> Result<Self, DecodeError> {
        crate::taylor::config::note_raw_series();
        let nonzero: Vec<u32> = Decode::decode(decoder)?;
        let n = u64::decode(decoder)? as usize;
        let mut coeffs = Vec::with_capacity(n);
        for _ in 0..n {
            let re = f64::decode(decoder)?;
            let im = f64::decode(decoder)?;
            coeffs.push(Complex64::new(re, im));
        }
        Ok(Self { coeffs, nonzero })
    }
}

const RV_RE: u8 = 0;
const RV_ST: u8 = 1;
const RV_LO: u8 = 2;
const RV_CM: u8 = 3;
const RV_VE: u8 = 4;
const RV_DA: u8 = 5;
const RV_CD: u8 = 6;
const RV_ARR: u8 = 7;

impl Encode for RosyValue {
    fn encode<E: Encoder>(&self, encoder: &mut E) -> Result<(), EncodeError> {
        match self {
            RosyValue::RE(v) => {
                RV_RE.encode(encoder)?;
                v.encode(encoder)
            }
            RosyValue::ST(v) => {
                RV_ST.encode(encoder)?;
                v.encode(encoder)
            }
            RosyValue::LO(v) => {
                RV_LO.encode(encoder)?;
                v.encode(encoder)
            }
            RosyValue::CM(v) => {
                RV_CM.encode(encoder)?;
                v.re.encode(encoder)?;
                v.im.encode(encoder)
            }
            RosyValue::VE(v) => {
                RV_VE.encode(encoder)?;
                v.encode(encoder)
            }
            RosyValue::DA(v) => {
                RV_DA.encode(encoder)?;
                v.encode(encoder)
            }
            RosyValue::CD(v) => {
                RV_CD.encode(encoder)?;
                v.encode(encoder)
            }
            RosyValue::Arr(v) => {
                RV_ARR.encode(encoder)?;
                v.encode(encoder)
            }
        }
    }
}

impl<C> Decode<C> for RosyValue {
    fn decode<D: Decoder<Context = C>>(decoder: &mut D) -> Result<Self, DecodeError> {
        match u8::decode(decoder)? {
            RV_RE => Ok(RosyValue::RE(Decode::decode(decoder)?)),
            RV_ST => Ok(RosyValue::ST(Decode::decode(decoder)?)),
            RV_LO => Ok(RosyValue::LO(Decode::decode(decoder)?)),
            RV_CM => {
                let re = f64::decode(decoder)?;
                let im = f64::decode(decoder)?;
                Ok(RosyValue::CM(Complex64::new(re, im)))
            }
            RV_VE => Ok(RosyValue::VE(Decode::decode(decoder)?)),
            RV_DA => Ok(RosyValue::DA(Decode::decode(decoder)?)),
            RV_CD => Ok(RosyValue::CD(Decode::decode(decoder)?)),
            RV_ARR => Ok(RosyValue::Arr(Decode::decode(decoder)?)),
            _ => Err(DecodeError::Other("unknown RosyValue tag")),
        }
    }
}
