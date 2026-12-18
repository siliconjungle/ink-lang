//! Versioned, host-owned snapshots of a field and an in-flight transaction.
//! The host must authenticate the digest separately from the stored bytes.
//! No callbacks, executable code, VM memory, policies or thread state travel.
use super::*;
use sha2::{Digest, Sha256};

const MAGIC: &[u8; 8] = b"INKGEN\0\x01";
const DIRTY: u8 = 1;
const OUTPUT: u8 = 2;
const PATCH: u8 = 4;
const INVALID: &str = "invalid generation checkpoint";
const TOO_LARGE: &str = "generation checkpoint exceeds limit";

/// Persist the bytes under the digest and bind that digest to the trusted
/// save transaction. An untrusted file plus its own checksum is insufficient.
pub struct Checkpoint {
    pub bytes: Vec<u8>,
    pub sha256: [u8; 32],
}

struct Writer {
    bytes: Vec<u8>,
    limit: usize,
}
impl Writer {
    fn put(&mut self, data: &[u8]) -> LangResult<()> {
        if data.len() > self.limit - self.bytes.len() {
            return Err(TOO_LARGE.into());
        }
        self.bytes.try_reserve(data.len()).map_err(|_| TOO_LARGE)?;
        self.bytes.extend_from_slice(data);
        Ok(())
    }
    fn word(&mut self, n: u32) -> LangResult<()> {
        self.put(&n.to_le_bytes())
    }
    fn size(&mut self, n: usize) -> LangResult<()> {
        self.word(n.try_into().map_err(|_| TOO_LARGE)?)
    }
    fn cell(&mut self, cell: Cell) -> LangResult<()> {
        for axis in cell {
            self.word(axis as u32)?;
        }
        Ok(())
    }
    fn rows(&mut self, rows: &[Row]) -> LangResult<()> {
        self.size(rows.len())?;
        for row in rows {
            self.word(row.key)?;
            self.size(row.words.len())?;
            for &word in &row.words {
                self.word(word)?;
            }
        }
        Ok(())
    }
}

struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> LangResult<&'a [u8]> {
        let (data, rest) = self.0.split_at_checked(len).ok_or(INVALID)?;
        self.0 = rest;
        Ok(data)
    }
    fn word(&mut self) -> LangResult<u32> {
        let bytes = self.take(4)?.try_into().map_err(|_| INVALID)?;
        Ok(u32::from_le_bytes(bytes))
    }
    fn count(&mut self, limit: usize, width: usize) -> LangResult<usize> {
        let n = self.word()? as usize;
        if n > limit || n > self.0.len() / width {
            return Err(TOO_LARGE.into());
        }
        Ok(n)
    }
    fn cell(&mut self) -> LangResult<Cell> {
        Ok([
            self.word()? as i32,
            self.word()? as i32,
            self.word()? as i32,
        ])
    }
    fn rows(&mut self, limits: Limits, allow_empty: bool) -> LangResult<Vec<Row>> {
        let n = self.count(limits.rows_per_cell, 8)?;
        if !allow_empty && n == 0 {
            return Err(INVALID.into());
        }
        let mut rows = Vec::<Row>::new();
        let mut left = limits.words_per_cell;
        for _ in 0..n {
            let key = self.word()?;
            if rows.last().is_some_and(|r| r.key >= key) {
                return Err(INVALID.into());
            }
            let len = self.count(left, 4)?;
            left -= len;
            let words = (0..len).map(|_| self.word()).collect::<LangResult<_>>()?;
            rows.push(Row { key, words });
        }
        Ok(rows)
    }
    fn graph(&mut self, algorithms: &Algorithms, limits: Limits) -> LangResult<Field> {
        if self.take(MAGIC.len())? != MAGIC {
            return Err("unsupported generation checkpoint format".into());
        }
        let seed = self.word()?;
        let mut sources = BTreeSet::new();
        for _ in 0..self.count(u32::MAX as usize, 4)? {
            let layer = self.word()?;
            if sources.last().is_some_and(|&a| a >= layer) {
                return Err(INVALID.into());
            }
            sources.insert(layer);
        }
        let mut stages = vec![];
        for _ in 0..self.count(128, 12)? {
            let layer = self.word()?;
            let len = self.count(u32::MAX as usize, 1)?;
            let revision = std::str::from_utf8(self.take(len)?)
                .map_err(|_| INVALID)?
                .to_owned();
            let mut inputs = vec![];
            for _ in 0..self.count(256, 16)? {
                inputs.push(Tap {
                    layer: self.word()?,
                    offset: self.cell()?,
                });
            }
            let stage = Stage {
                layer,
                revision,
                inputs,
            };
            // Check even stages that finished before the checkpoint.
            algorithms.check_revision(&stage)?;
            stages.push(stage);
        }
        Field::new(seed, sources, stages, limits)
    }
}

impl Job {
    /// Freeze the committed field and the uncommitted progress together.
    /// Refuses stale jobs. Caps output while encoding, including sparse rows.
    pub fn checkpoint(&self, field: &Field, max_bytes: usize) -> LangResult<Checkpoint> {
        self.check(field)?;
        let mut w = Writer {
            bytes: Vec::new(),
            limit: max_bytes,
        };
        w.put(MAGIC)?;
        w.word(field.seed)?;
        w.size(field.sources.len())?;
        for &layer in &field.sources {
            w.word(layer)?;
        }
        w.size(field.stages.len())?;
        for s in &field.stages {
            w.word(s.layer)?;
            w.size(s.revision.len())?;
            w.put(s.revision.as_bytes())?;
            w.size(s.inputs.len())?;
            for tap in &s.inputs {
                w.word(tap.layer)?;
                w.cell(tap.offset)?;
            }
        }
        w.size(field.input.len())?;
        for (a, rows) in &field.input {
            w.word(a.layer)?;
            w.cell(a.cell)?;
            w.rows(rows)?;
        }
        w.size(self.evaluated)?;
        for (i, stage) in field.stages.iter().enumerate() {
            w.size(field.required[i].len())?;
            for &cell in &field.required[i] {
                let addr = Address {
                    layer: stage.layer,
                    cell,
                };
                w.cell(cell)?;
                let mut flags = if field.dirty[i].contains(&cell) {
                    DIRTY
                } else {
                    0
                };
                let output = field.output.get(&addr);
                let patch = self.patch.get(&addr);
                if output.is_some() {
                    flags |= OUTPUT;
                }
                if patch.is_some() {
                    flags |= PATCH;
                }
                w.put(&[flags])?;
                if let Some(rows) = output {
                    w.rows(rows)?;
                }
                if let Some(rows) = patch {
                    w.rows(rows)?;
                }
            }
        }
        Ok(Checkpoint {
            sha256: Sha256::digest(&w.bytes).into(),
            bytes: w.bytes,
        })
    }

    /// Open a checkpoint pinned by the host. Supply fresh execution grants by
    /// registering the approved algorithms again. No generator is run here.
    pub fn resume(
        bytes: &[u8],
        expected: &[u8; 32],
        max_bytes: usize,
        limits: Limits,
        algorithms: &Algorithms,
    ) -> LangResult<(Field, Job)> {
        if bytes.len() > max_bytes {
            return Err(TOO_LARGE.into());
        }
        if Sha256::digest(bytes).as_slice() != expected {
            return Err("generation checkpoint digest mismatch".into());
        }
        let mut r = Reader(bytes);
        let mut field = r.graph(algorithms, limits)?;
        for _ in 0..r.count(limits.input_cells, 24)? {
            let addr = Address {
                layer: r.word()?,
                cell: r.cell()?,
            };
            if !field.sources.contains(&addr.layer)
                || field
                    .input
                    .last_key_value()
                    .is_some_and(|(&last, _)| last >= addr)
            {
                return Err(INVALID.into());
            }
            field.input.insert(addr, r.rows(limits, false)?);
        }
        let evaluated = r.word()? as usize;
        // Stages and cells are encoded in evaluation order. A cell entered the
        // frontier if it was directly dirty or one of its parents changed.
        // Rebuild that exact prefix while checking the read halo, without
        // running a generator or accepting a separate serialized work queue.
        let mut left = evaluated;
        let mut queue = vec![BTreeSet::new(); field.stages.len()];
        let mut patch = Data::new();
        let mut remaining = limits.cells;
        for (i, stage) in field.stages.iter().enumerate() {
            let count = r.count(remaining, 13)?;
            remaining -= count;
            for _ in 0..count {
                let cell = r.cell()?;
                if field.required[i].last().is_some_and(|&last| last >= cell) {
                    return Err(INVALID.into());
                }
                let flags = r.take(1)?[0];
                if flags & !(DIRTY | OUTPUT | PATCH) != 0 {
                    return Err(INVALID.into());
                }
                let mut scheduled = flags & DIRTY != 0;
                for tap in &stage.inputs {
                    let parent = translated(cell, tap.offset, false).ok_or(INVALID)?;
                    if field
                        .index
                        .get(&tap.layer)
                        .is_some_and(|&j| !field.required[j].contains(&parent))
                    {
                        return Err("missing generation checkpoint dependency".into());
                    }
                    scheduled = scheduled
                        || patch.contains_key(&Address {
                            layer: tap.layer,
                            cell: parent,
                        });
                }
                if scheduled && left > 0 {
                    left -= 1;
                } else {
                    if flags & PATCH != 0 {
                        return Err("generation change outside evaluated prefix".into());
                    }
                    if scheduled {
                        queue[i].insert(cell);
                    }
                }
                field.required[i].insert(cell);
                let addr = Address {
                    layer: stage.layer,
                    cell,
                };
                if flags & DIRTY != 0 {
                    field.dirty[i].insert(cell);
                }
                if flags & OUTPUT != 0 {
                    field.output.insert(addr, r.rows(limits, false)?);
                }
                if flags & PATCH != 0 {
                    let rows = r.rows(limits, true)?;
                    if rows == field.rows(addr) {
                        return Err(INVALID.into());
                    }
                    patch.insert(addr, rows);
                }
            }
        }
        if !r.0.is_empty() {
            return Err("trailing generation checkpoint data".into());
        }
        if left != 0 {
            return Err("inconsistent generation checkpoint progress".into());
        }
        let job = Job {
            epoch: field.epoch.clone(),
            queue,
            current: 0,
            patch,
            evaluated,
        };
        Ok((field, job))
    }
}
