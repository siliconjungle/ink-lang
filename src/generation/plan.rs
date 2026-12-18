//! Platform-independent generation plan, admission and checkpoint format.
//! Each host supplies its own verified archives, budgets and storage.
//! No path, URL or capability is read from a plan.
use super::*;
use crate::sandbox::{guest_digest, Result};
use std::sync::atomic::AtomicBool;
mod state;
pub(crate) use state::FILE_LIMIT;

pub(crate) const MAX_INSTANCES: usize = 8;
pub(crate) const LIMITS: Limits = Limits {
    cells: 16_384,
    input_cells: 16_384,
    rows_per_cell: 8,
    words_per_cell: 64,
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Plan {
    format: u32,
    seed: u32,
    sources: Vec<Layer>,
    stages: Vec<Generator>,
    #[serde(default)]
    writes: Vec<Edit>,
    demand: Option<Vec<Window>>,
    #[serde(default)]
    invalidate: Vec<Window>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Generator {
    layer: Layer,
    entry: String,
    inputs: Vec<Input>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    layer: Layer,
    offset: Cell,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    layer: Layer,
    cell: Cell,
    rows: Vec<Row>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Window {
    layer: Layer,
    low: Cell,
    high: Cell,
}
impl Window {
    fn region(&self) -> Region {
        Region {
            low: self.low,
            high: self.high,
        }
    }
}

impl Generator {
    fn stage(&self, revision: String) -> Stage {
        Stage {
            layer: self.layer,
            revision,
            inputs: self
                .inputs
                .iter()
                .map(|v| Tap {
                    layer: v.layer,
                    offset: v.offset,
                })
                .collect(),
        }
    }
}

fn digest(v: impl Serialize) -> Result<String> {
    Ok(state::hex_digest(
        &serde_json::to_vec(&v).map_err(|e| e.to_string())?,
    ))
}
type Provenance = Option<BTreeMap<String, crate::package_registry::Receipt>>;
impl Plan {
    fn shape(&self) -> Result<String> {
        digest((self.format, self.seed, &self.sources, &self.stages))
    }

    pub(crate) fn check(&self, layers: impl Iterator<Item = Layer>, workers: usize) -> Result<()> {
        let plan = self;
        let bindings: BTreeSet<_> = layers.collect();
        if plan.format != 1
            || plan.stages.is_empty()
            || plan.stages.len() != bindings.len()
            || workers == 0
            || workers > MAX_INSTANCES / plan.stages.len()
            || plan.sources.len() > 32
            || plan.writes.len() > LIMITS.input_cells
            || plan.invalidate.len() > 32
            || plan.demand.as_ref().is_some_and(|d| d.len() > 32)
        {
            return Err("invalid generation plan, binding count or work limit".into());
        }
        if plan.sources.iter().collect::<BTreeSet<_>>().len() != plan.sources.len() {
            return Err("duplicate generation source".into());
        }
        let mut stages = Vec::new();
        for s in &plan.stages {
            if !bindings.contains(&s.layer)
                || s.entry.is_empty()
                || s.entry.len() > 256
                || s.inputs.len() > 32
            {
                return Err("invalid generator entry, binding or input count".into());
            }
            stages.push(s.stage(s.entry.clone()));
        }
        Field::new(plan.seed, plan.sources.iter().copied(), stages, LIMITS)?;
        Ok(())
    }

    /// Validate the complete read graph before asking the host to admit any
    /// package. The host must bind each layer separately, even for duplicates.
    pub(crate) fn prepare(
        &self,
        layers: impl Iterator<Item = Layer>,
        workers: usize,
        isolated: bool,
        provenance: Provenance,
        mut link: impl FnMut(&mut Algorithms, Layer, &str) -> Result<String>,
    ) -> Result<Prepared> {
        self.check(layers, workers)?;
        let mut algorithms = Algorithms::default();
        let mut stages = Vec::new();
        for g in &self.stages {
            let revision = link(&mut algorithms, g.layer, &g.entry)
                .map_err(|e| format!("generation layer {}: {e}", g.layer))?;
            stages.push(g.stage(revision));
        }
        let guest = guest_digest();
        let graph = digest(("ink.field.v1", &guest, self.seed, &self.sources, &stages))?;
        Ok(Prepared {
            algorithms,
            shape: self.shape()?,
            stages,
            workers,
            isolated,
            provenance,
            guest,
            graph,
        })
    }
}

pub(crate) struct Prepared {
    algorithms: Algorithms,
    shape: String,
    stages: Vec<Stage>,
    workers: usize,
    isolated: bool,
    provenance: Provenance,
    guest: String,
    graph: String,
}

pub(crate) struct Generation {
    pub receipt: Vec<u8>,
    pub checkpoint: Option<Vec<u8>>,
}

#[derive(Serialize)]
/// One retained row, including the stable layer, cell and key.
pub struct Generated<'a> {
    pub id: Identity,
    pub words: &'a [u32],
    pub changed: bool,
}
#[derive(Serialize)]
/// Complete retained rows (including upstream cells) and removed identities.
pub struct Output<'a> {
    pub rows: Vec<Generated<'a>>,
    pub removed: Vec<Identity>,
}

#[derive(Serialize)]
/// Host-visible proposal. Pending work has no output, including no removals.
pub struct Receipt<'a> {
    pub format: u32,
    pub graph_sha256: String,
    pub request_sha256: String,
    pub guest_sha256: String,
    pub provenance: &'a Option<BTreeMap<String, crate::package_registry::Receipt>>,
    pub checkpoint_sha256: Option<String>,
    pub isolated: bool,
    pub workers_per_stage: usize,
    pub status: &'static str,
    pub demanded: usize,
    pub evaluated: usize,
    pub changed_cells: usize,
    pub output: Option<Output<'a>>,
}

impl Prepared {
    /// Save bytes and report bytes are staged together. The caller must
    /// recheck authorization before releasing either of them.
    pub(crate) fn generate(
        &self,
        plan: Plan,
        budget: usize,
        resume: Option<(&[u8], &str)>,
        save: bool,
    ) -> Result<Generation> {
        self.run(plan, budget, resume, save, &AtomicBool::new(false), |_| {
            Ok(())
        })
    }

    pub(super) fn run(
        &self,
        plan: Plan,
        budget: usize,
        resume: Option<(&[u8], &str)>,
        save: bool,
        cancel: &AtomicBool,
        review: impl FnOnce(&Receipt<'_>) -> Result<()>,
    ) -> Result<Generation> {
        if !(1..=LIMITS.cells).contains(&budget) {
            return Err("invalid generation budget".into());
        }
        plan.check(self.stages.iter().map(|s| s.layer), self.workers)?;
        if plan.shape()? != self.shape {
            return Err("generation plan changed, prepare another generator".into());
        }
        let graph = self.graph.clone();
        let request = digest(&plan)?;
        let state::Run {
            mut field,
            mut job,
            mut evicted,
        } = state::Run::start(
            plan,
            self.stages.clone(),
            &self.algorithms,
            resume,
            &graph,
            &request,
        )?;
        let progress = job.advance(&field, &self.algorithms, budget, self.workers, cancel)?;
        let (output, checkpoint) = match progress.status {
            Status::Complete => {
                let mut changed = BTreeSet::new();
                for delta in job.commit(&mut field)? {
                    if delta.value.is_some() {
                        changed.insert(delta.id);
                    } else {
                        evicted.push(delta.id);
                    }
                }
                evicted.sort_unstable();
                let checkpoint = save
                    .then(|| state::encode(&field, &field.start(), graph.clone(), None))
                    .transpose()?;
                let rows = field
                    .generated()
                    .map(|(id, words)| Generated {
                        id,
                        words,
                        changed: changed.contains(&id),
                    })
                    .collect();
                (
                    Some(Output {
                        rows,
                        removed: evicted,
                    }),
                    checkpoint,
                )
            }
            Status::Pending => {
                if !save {
                    return Err("generation budget reached, use --save NEW_FILE to pause".into());
                }
                let checkpoint = state::encode(
                    &field,
                    &job,
                    graph.clone(),
                    Some((request.clone(), evicted)),
                )?;
                (None, Some(checkpoint))
            }
            Status::Cancelled => return Err("generation cancelled".into()),
        };
        let receipt = Receipt {
            format: 1,
            graph_sha256: graph,
            request_sha256: request,
            guest_sha256: self.guest.clone(),
            provenance: &self.provenance,
            checkpoint_sha256: checkpoint.as_deref().map(state::hex_digest),
            isolated: self.isolated,
            workers_per_stage: self.workers,
            status: if output.is_some() {
                "complete"
            } else {
                "pending"
            },
            demanded: field.demanded(),
            evaluated: progress.evaluated,
            changed_cells: progress.changed,
            output,
        };
        // Serialize before crossing either output boundary. A pending receipt
        // must never contain speculative rows or removals.
        let mut bytes = serde_json::to_vec(&receipt).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        if bytes.len() > 48 << 20 {
            return Err("generation report exceeds host limit".into());
        }
        review(&receipt)?;
        Ok(Generation {
            receipt: bytes,
            checkpoint,
        })
    }
}
