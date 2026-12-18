use super::*;
use crate::sandbox::{Outcome, Policy, Report, Session};
use serde_json::{json, Value};
use std::sync::Mutex;

/// Ports preserve declaration order. Cells have a canonical ascending key order.
#[derive(Debug, Serialize)]
pub struct Port<'a> {
    pub rows: &'a [Row],
}
#[derive(Debug, Serialize)]
pub struct Request<'a> {
    pub seed: u32,
    pub layer: Layer,
    pub x: u32,
    pub y: u32,
    pub z: u32,
    pub ports: Vec<Port<'a>>,
}
impl Request<'_> {
    pub fn cell(&self) -> Cell {
        [self.x as i32, self.y as i32, self.z as i32]
    }
}
type Callback = dyn Fn(usize, &Request<'_>) -> LangResult<Vec<Row>> + Send + Sync;
struct Algorithm {
    revision: String,
    callback: Box<Callback>,
    instances: Option<usize>,
}

/// A host callback is trusted and must be pure. Untrusted source must use
/// `package` or `isolated_package`. Neither grants actions, mutable state,
/// clocks, paths or a random device.
#[derive(Default)]
pub struct Algorithms {
    entries: BTreeMap<Layer, Algorithm>,
}
impl Algorithms {
    pub fn trusted(
        &mut self,
        layer: Layer,
        revision: &str,
        run: impl Fn(&Request<'_>) -> LangResult<Vec<Row>> + Send + Sync + 'static,
    ) {
        self.entries.insert(
            layer,
            Algorithm {
                revision: revision.to_owned(),
                instances: None,
                callback: Box::new(move |_, request| run(request)),
            },
        );
    }

    /// Each worker owns a separate metered instance. Preparing all of them
    /// succeeds or the previous registered algorithm remains in place.
    pub fn package(
        &mut self,
        layer: Layer,
        archive: &[u8],
        policy: Policy,
        entry: &str,
        instances: usize,
    ) -> LangResult<String> {
        self.prepare(
            layer,
            &policy,
            entry,
            instances,
            || {
                let session = Session::new(archive, policy.clone())?;
                Ok((session.report().clone(), session))
            },
            Session::invoke,
        )
    }

    /// Register a pure generator in restricted processes supplied by a trusted
    /// host. The factory must return a fresh worker from a WorkerPool. It may
    /// authenticate a signed catalog before returning the worker. No executable
    /// path, choice of trust root or worker budget comes from the package.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn isolated_package(
        &mut self,
        layer: Layer,
        archive: &[u8],
        policy: &Policy,
        entry: &str,
        instances: usize,
        mut spawn: impl FnMut() -> LangResult<crate::sandbox::process::Worker>,
    ) -> LangResult<String> {
        let guest = crate::sandbox::guest_digest();
        self.prepare(
            layer,
            policy,
            entry,
            instances,
            || {
                let mut worker = spawn()?;
                if worker.isolation().is_none() || worker.guest_sha256() != guest {
                    return Err("expected an isolated worker with the same compiler guest".into());
                }
                let admission = worker.open(archive, policy, None)?;
                Ok((admission.report, worker))
            },
            |worker, entry, args| worker.propose(entry, args)?.accept(),
        )
    }

    fn prepare<T: Send + 'static>(
        &mut self,
        layer: Layer,
        policy: &Policy,
        entry: &str,
        instances: usize,
        mut open: impl FnMut() -> LangResult<(Report, T)>,
        invoke: fn(&mut T, &str, &Value) -> LangResult<Outcome>,
    ) -> LangResult<String> {
        if !(1..=32).contains(&instances) {
            return Err("expected 1..32 generation instances".into());
        }
        if !policy.entries.contains_key(entry) {
            return Err("missing generator grant".into());
        }
        let mut pool = vec![];
        let mut revision = String::new();
        for _ in 0..instances {
            let (report, session) = open()?;
            if !report
                .entries
                .get(entry)
                .is_some_and(|d| d.kind == "fn" && d.requires == Default::default())
            {
                return Err("generator must be a public pure function".into());
            }
            let current = format!(
                "ink-v1/{}/{}/{}",
                report.package_sha256, report.program_sha256, entry
            );
            if report.package_sha256 != policy.package_sha256
                || (!pool.is_empty() && revision != current)
            {
                return Err("inconsistent generator admission".into());
            }
            revision = current;
            pool.push(Mutex::new(session));
        }
        let entry = entry.to_owned();
        self.entries.insert(
            layer,
            Algorithm {
                revision: revision.clone(),
                instances: Some(instances),
                callback: Box::new(move |worker, request| {
                    let mut session = pool[worker]
                        .lock()
                        .map_err(|_| "generation sandbox unavailable")?;
                    let result = invoke(&mut session, &entry, &json!([request]))?;
                    if result.committed || result.version != 0 || !result.events.is_empty() {
                        return Err("unexpected generator side effect".into());
                    }
                    serde_json::from_value(result.result)
                        .map_err(|e| format!("invalid generation output: {e}"))
                }),
            },
        );
        Ok(revision)
    }
    fn get(&self, stage: &Stage) -> LangResult<&Algorithm> {
        let algorithm = self
            .entries
            .get(&stage.layer)
            .ok_or("unregistered generation stage")?;
        if algorithm.revision != stage.revision {
            return Err("generation revision mismatch".into());
        }
        Ok(algorithm)
    }
    pub(super) fn check_revision(&self, stage: &Stage) -> LangResult<()> {
        self.get(stage).map(|_| ())
    }
    pub(super) fn schedule(
        &self,
        stage: &Stage,
        available: usize,
        workers: usize,
    ) -> LangResult<(usize, usize)> {
        let algorithm = self.get(stage)?;
        // No thread creation on a single-threaded Wasm host. An untrusted
        // instance gets at most one invocation before the next cancel check.
        let workers = if cfg!(target_family = "wasm") {
            1
        } else {
            workers
        };
        if let Some(n) = algorithm.instances {
            let batch = available.min(workers.min(n));
            return Ok((batch, batch));
        }
        // Amortize scoped thread creation for small trusted callbacks. The
        // host can always ask for a smaller batch via the evaluation budget.
        let batch = available.min(1024);
        Ok((batch, workers.min(batch.div_ceil(128))))
    }
    pub(super) fn run(
        &self,
        stage: &Stage,
        request: &Request<'_>,
        worker: usize,
    ) -> LangResult<Vec<Row>> {
        let algorithm = self.get(stage)?;
        (algorithm.callback)(worker, request)
    }
}
