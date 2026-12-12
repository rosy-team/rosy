//! Buffers handed to MPI collectives, kept from one call to the next.
//!
//! MPI transports that map a peer's memory directly (UCX's xpmem, which
//! hcoll's collectives use between ranks on one node) attach to the buffers
//! a collective is given and cache each attachment by address, with no
//! limit and no way to see the peer free the memory. A fresh heap buffer on
//! every call leaves an attachment, and a memory mapping, behind for each
//! new address. Over a long run they reach the kernel's limit on mappings
//! per process (`vm.max_map_count`, 65530 by default); the next attach
//! fails with "Cannot allocate memory" and the collective crashes.
//!
//! The collectives that run every step therefore pass MPI this thread's
//! buffers for their element type, which are reused and only grow
//! (doubling), so a long run hands MPI a few addresses, not millions.

use std::any::{Any, TypeId};
use std::cell::RefCell;

use mpi::collective::Operation;
use mpi::topology::SimpleCommunicator;
use mpi::traits::*;

/// One send and one receive buffer for one element type.
pub(crate) struct Arena<T> {
    pub send: Vec<T>,
    pub recv: Vec<T>,
}

impl<T> Default for Arena<T> {
    fn default() -> Self {
        Arena { send: Vec::new(), recv: Vec::new() }
    }
}

thread_local! {
    static ARENAS: RefCell<rustc_hash::FxHashMap<TypeId, Box<dyn Any>>> =
        RefCell::new(rustc_hash::FxHashMap::default());
}

/// Runs `f` with this thread's buffers for `T`. They are taken out of the
/// table for the call, so `f` may use other types' buffers; a nested call
/// for the same type gets new (unkept) buffers.
pub(crate) fn with_arena<T: 'static, R>(f: impl FnOnce(&mut Arena<T>) -> R) -> R {
    let key = TypeId::of::<T>();
    let mut arena: Arena<T> = ARENAS.with(|a| {
        a.borrow_mut()
            .get_mut(&key)
            .and_then(|b| b.downcast_mut::<Arena<T>>())
            .map(std::mem::take)
            .unwrap_or_default()
    });
    let out = f(&mut arena);
    ARENAS.with(|a| {
        let mut table = a.borrow_mut();
        match table.get_mut(&key).and_then(|b| b.downcast_mut::<Arena<T>>()) {
            Some(slot) => *slot = arena,
            None => {
                table.insert(key, Box::new(arena));
            }
        }
    });
    out
}

/// Makes room for `len` elements in the emptied `buf` without moving it,
/// unless it is too small; then it grows to the next power of two.
pub(crate) fn clear_for<T>(buf: &mut Vec<T>, len: usize) {
    buf.clear();
    if buf.capacity() < len {
        buf.reserve(len.next_power_of_two());
    }
}

/// Clears `buf` and fills it with `len` default values, reusing its memory.
pub(crate) fn refill<T: Clone + Default>(buf: &mut Vec<T>, len: usize) {
    clear_for(buf, len);
    buf.resize(len, T::default());
}

/// Every rank's `mine`, in rank order (`MPI_Allgather` of one value).
pub(crate) fn all_gather_one<T>(world: &SimpleCommunicator, mine: &T) -> Vec<T>
where
    T: Equivalence + Clone + Default + 'static,
{
    let ranks = world.size() as usize;
    with_arena(|arena: &mut Arena<T>| {
        refill(&mut arena.recv, ranks);
        world.all_gather_into(mine, &mut arena.recv[..]);
        arena.recv.clone()
    })
}

/// `op` over every rank's `mine`, element by element (`MPI_Allreduce`).
/// `fill` writes this rank's values into the (zeroed) send buffer.
pub(crate) fn all_reduce<T, O>(
    world: &SimpleCommunicator,
    len: usize,
    fill: impl FnOnce(&mut [T]),
    op: O,
) -> Vec<T>
where
    T: Equivalence + Clone + Default + 'static,
    O: Operation,
{
    with_arena(|arena: &mut Arena<T>| {
        // One spare element each keeps them off dangling pointers when
        // `len` is 0 (see `pstore::exchange`).
        refill(&mut arena.send, len + 1);
        refill(&mut arena.recv, len + 1);
        fill(&mut arena.send[..len]);
        world.all_reduce_into(&arena.send[..len], &mut arena.recv[..len], op);
        arena.recv[..len].to_vec()
    })
}
