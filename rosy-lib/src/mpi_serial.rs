//! Serial stand-in for [`crate::mpi::RosyMPIContext`].
//!
//! `PNPRO` and procedure captures reference `rosy_mpi_context` even in
//! programs that never `PLOOP`. Those builds must not pull in the `mpi`
//! crate (libffi / system MPI). Size and rank are 1 and 0.

use anyhow::{Result, ensure};

use crate::RE;

pub struct RosyMPIContext {
    pub size: i32,
    pub rank: i32,
}

impl RosyMPIContext {
    pub fn new() -> Result<Self> {
        Ok(Self { size: 1, rank: 0 })
    }

    /// `PLOOP I start end` on one process: only `PLOOP I 1 1` is allowed,
    /// as in COSY's MPI build. Returns the index, 1.
    pub fn ploop_enter(&mut self, start: RE, end: RE, _line: u32) -> Result<RE> {
        ensure!(
            start == 1.0,
            "PLOOP index must start from 1 (got {start}), as in COSY"
        );
        ensure!(
            end == 1.0,
            "PLOOP end {end} is out of the allowed range: the 1 process of the enclosing \
             group must split evenly into {end} group(s)"
        );
        Ok(1.0)
    }

    pub fn ploop_exit(&mut self) {}

    /// COSY `PROOT`. One process is always the root.
    pub fn proot(&self) -> RE {
        1.0
    }

    pub fn sync_extent(&self, len: usize) -> Result<usize> {
        Ok(len)
    }

    pub fn coordinate<T>(
        &self,
        _value: &mut Vec<T>,
        _communication_standard: u8,
        _num_groups: &mut RE,
    ) -> Result<()> {
        Ok(())
    }

    pub fn coordinate_rows<T>(
        &self,
        _rows: &mut Vec<Vec<T>>,
        _communication_standard: u8,
        _num_groups: &mut RE,
    ) -> Result<()> {
        Ok(())
    }

    /// ENDPLOOP of an untyped variable on one process: nothing to exchange.
    pub fn coordinate_any(
        &self,
        _value: &mut crate::RosyValue,
        _communication_standard: u8,
        _num_groups: &mut RE,
    ) -> Result<()> {
        Ok(())
    }

    pub fn coordinate_grid<T>(
        &self,
        _grid: &mut Vec<Vec<Vec<T>>>,
        _communication_standard: u8,
        _num_groups: &mut RE,
    ) -> Result<()> {
        Ok(())
    }
}
