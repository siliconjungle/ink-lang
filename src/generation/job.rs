use super::*;
mod checkpoint;
pub use checkpoint::Checkpoint;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delta {
    pub id: Identity,
    pub value: Option<Vec<u32>>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Pending,
    Cancelled,
    Complete,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub status: Status,
    pub evaluated: usize,
    pub changed: usize,
}
/// A resumable transaction. Dropping it cancels all uncommitted work.
pub struct Job {
    epoch: Arc<()>,
    queue: Queue,
    current: usize,
    patch: Data,
    evaluated: usize,
}
impl Job {
    pub(super) fn new(field: &Field) -> Self {
        Self {
            epoch: field.epoch.clone(),
            queue: field.dirty.clone(),
            current: 0,
            patch: Data::new(),
            evaluated: 0,
        }
    }
    fn check(&self, field: &Field) -> LangResult<()> {
        if !Arc::ptr_eq(&self.epoch, &field.epoch) {
            return Err("stale generation job".into());
        }
        Ok(())
    }
    fn report(&self, status: Status) -> Progress {
        Progress {
            status,
            evaluated: self.evaluated,
            changed: self.patch.len(),
        }
    }
    fn evaluate(
        &self,
        field: &Field,
        algorithms: &Algorithms,
        stage: &Stage,
        cell: Cell,
        worker: usize,
    ) -> LangResult<Vec<Row>> {
        let mut ports = Vec::with_capacity(stage.inputs.len());
        for tap in &stage.inputs {
            let address = Address {
                layer: tap.layer,
                cell: translated(cell, tap.offset, false).ok_or("invalid generation cell")?,
            };
            ports.push(Port {
                rows: self
                    .patch
                    .get(&address)
                    .map(Vec::as_slice)
                    .unwrap_or_else(|| field.rows(address)),
            });
        }
        let [x, y, z] = cell.map(|n| n as u32);
        let request = Request {
            seed: field.seed,
            layer: stage.layer,
            x,
            y,
            z,
            ports,
        };
        algorithms
            .run(stage, &request, worker)
            .and_then(|rows| field.limits.normalize(rows))
            .map_err(|e| format!("generation layer {} at {cell:?}: {e}", stage.layer))
    }

    /// Use at most `budget` cell evaluations. A cancellation completes at the
    /// next batch boundary. Work within one batch sees the same committed
    /// parents. Every error leaves the batch queued in its entirety.
    pub fn advance(
        &mut self,
        field: &Field,
        algorithms: &Algorithms,
        mut budget: usize,
        workers: usize,
        cancel: &AtomicBool,
    ) -> LangResult<Progress> {
        self.check(field)?;
        if !(1..=32).contains(&workers) {
            return Err("expected 1..32 generation workers".into());
        }
        while self.current < self.queue.len() {
            let i = self.current;
            if self.queue[i].is_empty() {
                self.current += 1;
                continue;
            }
            if cancel.load(Ordering::Acquire) {
                return Ok(self.report(Status::Cancelled));
            }
            if budget == 0 {
                return Ok(self.report(Status::Pending));
            }
            let stage = &field.stages[i];
            let (batch_size, workers) =
                algorithms.schedule(stage, self.queue[i].len().min(budget), workers)?;
            let cells: Vec<_> = self.queue[i].iter().take(batch_size).copied().collect();
            let job = &*self;
            let compute = |worker: usize, batch: &[Cell]| {
                batch
                    .iter()
                    .map(|&cell| job.evaluate(field, algorithms, stage, cell, worker))
                    .collect::<LangResult<Vec<_>>>()
            };
            let results = if workers == 1 || cells.len() == 1 {
                compute(0, &cells)?
            } else {
                std::thread::scope(|scope| {
                    let mut handles = Vec::new();
                    for (worker, batch) in cells.chunks(cells.len().div_ceil(workers)).enumerate() {
                        handles.push(
                            std::thread::Builder::new()
                                .spawn_scoped(scope, move || compute(worker, batch))
                                .map_err(|e| e.to_string())?,
                        );
                    }
                    let mut rows = Vec::with_capacity(cells.len());
                    for handle in handles {
                        rows.extend(
                            handle
                                .join()
                                .map_err(|_| "host generation worker panicked")??,
                        );
                    }
                    Ok::<_, String>(rows)
                })?
            };
            budget -= cells.len();
            self.evaluated += cells.len();
            for (cell, rows) in cells.into_iter().zip(results) {
                self.queue[i].remove(&cell);
                let address = Address {
                    layer: stage.layer,
                    cell,
                };
                if rows != field.rows(address) {
                    self.patch.insert(address, rows);
                    Field::enqueue(address, &field.consumers, &field.required, &mut self.queue);
                }
            }
        }
        Ok(self.report(Status::Complete))
    }
    /// Commit only a complete job on the same unchanged field. Sorted changes
    /// let consumers maintain secondary collections without rebuilding them.
    pub fn commit(self, field: &mut Field) -> LangResult<Vec<Delta>> {
        self.check(field)?;
        if self.queue.iter().any(|q| !q.is_empty()) {
            return Err("unfinished generation job".into());
        }
        let mut deltas = vec![];
        for (address, rows) in self.patch {
            let previous = field.rows(address);
            for old in previous {
                if rows.binary_search_by_key(&old.key, |r| r.key).is_err() {
                    deltas.push(Delta {
                        id: Identity {
                            address,
                            key: old.key,
                        },
                        value: None,
                    });
                }
            }
            for row in &rows {
                if !previous
                    .binary_search_by_key(&row.key, |r| r.key)
                    .is_ok_and(|i| &previous[i] == row)
                {
                    deltas.push(Delta {
                        id: Identity {
                            address,
                            key: row.key,
                        },
                        value: Some(row.words.clone()),
                    });
                }
            }
            if rows.is_empty() {
                field.output.remove(&address);
            } else {
                field.output.insert(address, rows);
            }
        }
        deltas.sort_unstable_by_key(|d| d.id);
        field.dirty.iter_mut().for_each(BTreeSet::clear);
        field.epoch = Arc::new(());
        Ok(deltas)
    }
}
