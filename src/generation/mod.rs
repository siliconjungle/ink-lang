//! Demand-driven, bounded generation over independently addressed cells.
//!
//! The host declares a DAG of stages and all allowed reads. A job holds
//! speculative deltas until commit. Readers see the last committed collection
//! throughout generation, cancellation and failure.
use crate::LangResult;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
mod algorithms;
#[cfg(not(target_arch = "wasm32"))]
pub mod isolated;
mod job;
// Native CLI and the standalone Web worker use this adapter. The Wasm
// distribution library builds the same tree without a CLI.
#[cfg_attr(target_arch = "wasm32", allow(dead_code, unused_imports))]
pub(crate) mod plan;
pub use algorithms::{Algorithms, Port, Request};
pub use job::{Checkpoint, Delta, Job, Progress, Status};

pub type Cell = [i32; 3];
pub type Layer = u32;
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Address {
    pub layer: Layer,
    pub cell: Cell,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Identity {
    pub address: Address,
    pub key: u32,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    pub key: u32,
    pub words: Vec<u32>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tap {
    pub layer: Layer,
    pub offset: Cell,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stage {
    pub layer: Layer,
    pub revision: String,
    pub inputs: Vec<Tap>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Total demanded generated cells, including the halo, across all stages.
    pub cells: usize,
    pub input_cells: usize,
    pub rows_per_cell: usize,
    pub words_per_cell: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            cells: 65536,
            input_cells: 65536,
            rows_per_cell: 256,
            words_per_cell: 4096,
        }
    }
}
impl Limits {
    fn normalize(&self, mut rows: Vec<Row>) -> LangResult<Vec<Row>> {
        if rows.len() > self.rows_per_cell {
            return Err("generation row limit exceeded".into());
        }
        let mut words = self.words_per_cell;
        for row in &rows {
            words = words
                .checked_sub(row.words.len())
                .ok_or("generation word limit exceeded")?;
        }
        rows.sort_unstable_by_key(|v| v.key);
        if rows.windows(2).any(|pair| pair[0].key == pair[1].key) {
            return Err("duplicate generated key".into());
        }
        Ok(rows)
    }
}

/// Inclusive integer bounds. Refuse invalid or too large boxes before iterating.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Region {
    pub low: Cell,
    pub high: Cell,
}
impl Region {
    pub fn point(at: Cell) -> Self {
        Self { low: at, high: at }
    }
    fn cells(self, limit: usize) -> LangResult<impl Iterator<Item = Cell>> {
        let mut count = 1u64;
        for axis in 0..3 {
            let length = self.high[axis] as i64 - self.low[axis] as i64 + 1;
            if length <= 0 {
                return Err("invalid generation region".into());
            }
            count = count
                .checked_mul(length as u64)
                .ok_or("generation extent overflow")?;
            if count > limit as u64 {
                return Err("generation region exceeds cell limit".into());
            }
        }
        let [a, b, c] = self.low;
        let [x, y, z] = self.high;
        Ok((a..=x).flat_map(move |i| (b..=y).flat_map(move |j| (c..=z).map(move |k| [i, j, k]))))
    }
}
fn translated(cell: Cell, offset: Cell, reverse: bool) -> Option<Cell> {
    let mut result = cell;
    for axis in 0..3 {
        result[axis] = if reverse {
            cell[axis].checked_sub(offset[axis])?
        } else {
            cell[axis].checked_add(offset[axis])?
        };
    }
    Some(result)
}

type Queue = Vec<BTreeSet<Cell>>;
type Data = BTreeMap<Address, Vec<Row>>;
type Consumers = BTreeMap<Layer, Vec<(usize, Cell)>>;
/// Stable row identities are scoped to one field. Input layers are writable
/// only by the host. Each generated layer is owned by exactly one stage.
pub struct Field {
    seed: u32,
    sources: BTreeSet<Layer>,
    stages: Vec<Stage>,
    index: BTreeMap<Layer, usize>,
    consumers: Consumers,
    limits: Limits,
    required: Queue,
    dirty: Queue,
    input: Data,
    output: Data,
    epoch: Arc<()>,
}
impl Field {
    pub fn new(
        seed: u32,
        sources: impl IntoIterator<Item = Layer>,
        stages: Vec<Stage>,
        limits: Limits,
    ) -> LangResult<Self> {
        let sources: BTreeSet<_> = sources.into_iter().collect();
        if stages.is_empty() || stages.len() > 128 {
            return Err("expected 1..128 generation stages".into());
        }
        let mut index = BTreeMap::new();
        let mut consumers = Consumers::new();
        for (i, s) in stages.iter().enumerate() {
            if s.revision.is_empty() || s.inputs.len() > 256 {
                return Err("invalid generation revision or read limit".into());
            }
            for tap in &s.inputs {
                if !sources.contains(&tap.layer) && !index.contains_key(&tap.layer) {
                    return Err("stage reads unknown, self or later layer".into());
                }
                consumers
                    .entry(tap.layer)
                    .or_default()
                    .push((i, tap.offset));
            }
            if sources.contains(&s.layer) || index.insert(s.layer, i).is_some() {
                return Err("duplicate layer".into());
            }
        }
        let required = vec![BTreeSet::new(); stages.len()];
        Ok(Self {
            seed,
            sources,
            stages,
            index,
            consumers,
            limits,
            dirty: required.clone(),
            required,
            input: Data::new(),
            output: Data::new(),
            epoch: Arc::new(()),
        })
    }

    pub fn rows(&self, address: Address) -> &[Row] {
        self.input
            .get(&address)
            .or_else(|| self.output.get(&address))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }
    pub fn generated(&self) -> impl Iterator<Item = (Identity, &[u32])> {
        self.output.iter().flat_map(|(&address, rows)| {
            rows.iter().map(move |r| {
                (
                    Identity {
                        address,
                        key: r.key,
                    },
                    r.words.as_slice(),
                )
            })
        })
    }
    pub fn demanded(&self) -> usize {
        self.required.iter().map(BTreeSet::len).sum()
    }
    pub fn pending(&self) -> usize {
        self.dirty.iter().map(BTreeSet::len).sum()
    }

    /// Replace the active output windows and compute their transitive read halo
    /// before changing the field. Unloaded generated objects are reported once.
    pub fn demand(&mut self, windows: &[(Layer, Region)]) -> LangResult<Vec<Identity>> {
        let mut required = vec![BTreeSet::new(); self.stages.len()];
        let mut remaining = self.limits.cells;
        for &(layer, region) in windows {
            let i = *self.index.get(&layer).ok_or("unknown generated layer")?;
            for cell in region.cells(self.limits.cells)? {
                if required[i].insert(cell) {
                    remaining = remaining
                        .checked_sub(1)
                        .ok_or("generated cells exceed limit")?;
                }
            }
        }
        for (i, stage) in self.stages.iter().enumerate().rev() {
            let (parents, here) = required.split_at_mut(i);
            for &cell in &here[0] {
                for tap in &stage.inputs {
                    let input = translated(cell, tap.offset, false)
                        .ok_or("generation coordinate overflow")?;
                    if let Some(&j) = self.index.get(&tap.layer) {
                        if parents[j].insert(input) {
                            remaining = remaining
                                .checked_sub(1)
                                .ok_or("generation halo exceeds cell limit")?;
                        }
                    }
                }
            }
        }
        if required == self.required {
            return Ok(vec![]);
        }
        let mut removed = vec![];
        for (i, cells) in required.iter().enumerate() {
            self.dirty[i].retain(|cell| cells.contains(cell));
            self.dirty[i].extend(cells.difference(&self.required[i]).copied());
            for &cell in self.required[i].difference(cells) {
                let address = Address {
                    layer: self.stages[i].layer,
                    cell,
                };
                if let Some(rows) = self.output.remove(&address) {
                    removed.extend(rows.into_iter().map(|r| Identity {
                        address,
                        key: r.key,
                    }));
                }
            }
        }
        self.required = required;
        self.epoch = Arc::new(());
        Ok(removed)
    }

    fn enqueue(address: Address, consumers: &Consumers, required: &Queue, pending: &mut Queue) {
        for &(i, offset) in consumers.get(&address.layer).into_iter().flatten() {
            // Pending cells are a subset of the current demand. Equal counts
            // mean every possible reader is already scheduled.
            if pending[i].len() == required[i].len() {
                continue;
            }
            if let Some(cell) = translated(address.cell, offset, true) {
                if required[i].contains(&cell) {
                    pending[i].insert(cell);
                }
            }
        }
    }
    pub fn write(&mut self, address: Address, rows: Vec<Row>) -> LangResult<bool> {
        if !self.sources.contains(&address.layer) {
            return Err("host may only write input layers".into());
        }
        let rows = self.limits.normalize(rows)?;
        if rows == self.rows(address) {
            return Ok(false);
        }
        if rows.is_empty() {
            self.input.remove(&address);
        } else {
            if !self.input.contains_key(&address) && self.input.len() >= self.limits.input_cells {
                return Err("source cell limit exceeded".into());
            }
            self.input.insert(address, rows);
        }
        self.mark(address);
        self.epoch = Arc::new(());
        Ok(true)
    }
    fn mark(&mut self, address: Address) {
        if let Some(&i) = self.index.get(&address.layer) {
            if self.required[i].contains(&address.cell) {
                self.dirty[i].insert(address.cell);
            }
        } else {
            Self::enqueue(address, &self.consumers, &self.required, &mut self.dirty);
        }
    }
    pub fn invalidate(&mut self, layer: Layer, region: Region) -> LangResult<()> {
        if !self.sources.contains(&layer) && !self.index.contains_key(&layer) {
            return Err("unknown layer".into());
        }
        for cell in region.cells(self.limits.cells)? {
            self.mark(Address { layer, cell });
        }
        self.epoch = Arc::new(());
        Ok(())
    }
    pub fn revise(&mut self, layer: Layer, revision: String) -> LangResult<()> {
        if revision.is_empty() {
            return Err("empty generation revision".into());
        }
        let i = *self.index.get(&layer).ok_or("unknown generated layer")?;
        if self.stages[i].revision != revision {
            self.stages[i].revision = revision;
            self.dirty[i] = self.required[i].clone();
            self.epoch = Arc::new(());
        }
        Ok(())
    }
    pub fn start(&self) -> Job {
        Job::new(self)
    }
}
