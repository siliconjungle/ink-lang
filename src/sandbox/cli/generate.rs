//! Run a bounded, host-declared field. Archives and policies have separate
//! host paths. Neither a plan nor an algorithm supplies a file name.
use super::{load, read};
use crate::generation::{
    plan::{Plan, Prepared, FILE_LIMIT, LIMITS, MAX_INSTANCES},
    Layer,
};
use crate::sandbox::{
    process::{Mode, ProcessLimits, Quota, WorkerPool},
    Policy, Result,
};
use std::{collections::BTreeMap, fs, io::Write, path::Path};

const HELP: &str = "ink sandbox generate PLAN --bind LAYER ARCHIVE POLICY ... [--workers N] [--isolated] [--budget CELLS] [--resume FILE SHA256] [--save NEW_FILE] [--trust FILE --cache DIR (--source URL_OR_DIR | --offline)]";
struct Options<'a> {
    plan: Plan,
    bindings: BTreeMap<Layer, (&'a str, &'a str)>,
    budget: usize,
    workers: usize,
    isolated: bool,
    resume: Option<(&'a str, &'a str)>,
    save: Option<&'a str>,
}
impl<'a> Options<'a> {
    fn parse(args: &'a [String]) -> Result<Self> {
        let (path, mut flags) = args.split_first().ok_or(HELP)?;
        let plan: Plan = load(path, 2 << 20)?;
        let (mut budget, mut workers, mut resume, mut save) = (None, None, None, None);
        let mut isolated = false;
        let mut bindings = BTreeMap::new();
        while !flags.is_empty() {
            match flags {
                [op, id, pkg, policy, rest @ ..] if op == "--bind" => {
                    let id = id
                        .parse::<Layer>()
                        .map_err(|_| "expected numeric generator layer")?;
                    if bindings.len() >= MAX_INSTANCES
                        || bindings
                            .insert(id, (pkg.as_str(), policy.as_str()))
                            .is_some()
                    {
                        return Err("duplicate or excessive generator bindings".into());
                    }
                    flags = rest;
                }
                [op, rest @ ..] if op == "--isolated" && !isolated => {
                    isolated = true;
                    flags = rest;
                }
                [op, file, sha, rest @ ..] if op == "--resume" && resume.is_none() => {
                    resume = Some((file.as_str(), sha.as_str()));
                    flags = rest;
                }
                [op, value, rest @ ..] => {
                    match op.as_str() {
                        "--workers" if workers.is_none() => {
                            workers = Some(value.parse::<usize>().map_err(|_| HELP)?)
                        }
                        "--budget" if budget.is_none() => {
                            budget = Some(value.parse::<usize>().map_err(|_| HELP)?)
                        }
                        "--save" if save.is_none() => save = Some(value.as_str()),
                        _ => return Err(HELP.into()),
                    }
                    flags = rest;
                }
                _ => return Err(HELP.into()),
            }
        }
        let workers = workers.unwrap_or(1);
        let budget = budget.unwrap_or(LIMITS.cells);
        plan.check(bindings.keys().copied(), workers)?;
        if !(1..=LIMITS.cells).contains(&budget) {
            return Err("invalid generation budget".into());
        }
        Ok(Self {
            plan,
            bindings,
            budget,
            workers,
            isolated,
            resume,
            save,
        })
    }

    fn load_packages(&self) -> Result<BTreeMap<String, (Vec<u8>, Policy)>> {
        let mut bytes = 32usize << 20;
        let mut memory = 512u64 << 20;
        let mut packages = BTreeMap::new();
        for (&id, &(archive, policy)) in &self.bindings {
            let policy: Policy = load(policy, 2 << 20)?;
            policy.limits.validate()?;
            memory = memory
                .checked_sub(u64::from(policy.limits.memory_bytes) * self.workers as u64)
                .ok_or("aggregate generator memory limit exceeded")?;
            let data = read(archive, bytes.min(policy.limits.archive_bytes as usize))?;
            bytes -= data.len();
            packages.insert(id.to_string(), (data, policy));
        }
        Ok(packages)
    }

    fn link(
        &self,
        packages: &BTreeMap<String, (Vec<u8>, Policy)>,
        provenance: Option<BTreeMap<String, crate::package_registry::Receipt>>,
    ) -> Result<Prepared> {
        let isolated = if self.isolated {
            let quota = Quota {
                workers: MAX_INSTANCES as u32,
                memory_bytes: (MAX_INSTANCES as u64) << 29,
                ..Quota::default()
            };
            Some((
                WorkerPool::new(quota, quota)?,
                std::env::current_exe().map_err(|e| e.to_string())?,
            ))
        } else {
            None
        };
        self.plan.prepare(
            self.bindings.keys().copied(),
            self.workers,
            self.isolated,
            provenance,
            |algorithms, layer, entry| {
                let (archive, policy) = packages
                    .get(&layer.to_string())
                    .ok_or("missing generator binding")?;
                // The parent checks signed content as a single batch before
                // admission and again before releasing results. Workers receive
                // those same pinned bytes, never registry credentials or paths.
                if let Some((pool, exe)) = &isolated {
                    algorithms.isolated_package(layer, archive, policy, entry, self.workers, || {
                        pool.spawn(
                            u64::from(layer),
                            exe,
                            Mode::Local,
                            ProcessLimits::default(),
                            512 << 20,
                        )
                    })
                } else {
                    algorithms.package(layer, archive, policy.clone(), entry, self.workers)
                }
            },
        )
    }
}

pub(super) fn command(args: &[String], access: &[String]) -> Result<()> {
    let options = Options::parse(args)?;
    let packages = options.load_packages()?;
    let verify = || {
        crate::package_registry::gate_batch(
            access,
            packages.iter().map(|(id, (data, _))| (id, data.as_slice())),
        )
    };
    let provenance = verify()?;
    let prepared = options.link(&packages, provenance.clone())?;
    let resume = options
        .resume
        .map(|(path, sha)| read(path, FILE_LIMIT).map(|data| (data, sha)))
        .transpose()?;
    let result = prepared.generate(
        options.plan,
        options.budget,
        resume.as_ref().map(|(bytes, sha)| (bytes.as_slice(), *sha)),
        options.save.is_some(),
    )?;
    if verify()? != provenance {
        return Err("catalog changed during generation, reauthorize and retry".into());
    }
    if let (Some(path), Some(bytes)) = (options.save, result.checkpoint) {
        publish(path, &bytes)?;
    }
    std::io::stdout()
        .lock()
        .write_all(&result.receipt)
        .map_err(|e| e.to_string())
}

/// Unlike a mutable save slot, a generation output must never replace a
/// previous checkpoint, an input, or an existing alias of either.
fn publish(path: &str, data: &[u8]) -> Result<()> {
    let path = Path::new(path);
    let dir = path.parent().ok_or("invalid generation output")?;
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|_| "cannot stage generation output")?;
    let stage = dir.join(format!(
        ".ink-generation-{:032x}.tmp",
        u128::from_le_bytes(nonce)
    ));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&stage).map_err(|e| e.to_string())?;
    let result = (|| -> std::io::Result<()> {
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        fs::hard_link(&stage, path)
    })();
    let _ = fs::remove_file(stage);
    result.map_err(|e| format!("cannot publish new generation file: {e}"))
}
