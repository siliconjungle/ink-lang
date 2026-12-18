//! CLI execution on the local interpreter or the same interpreter in a
//! required restricted child. Only the parent handles files and catalogs.
use super::*;
use process::{Admission, Mode, ProcessLimits, Quota, Worker, WorkerPool};

pub(super) const MEMORY: u64 = 512 << 20;

pub(super) fn restricted(memory: u64) -> Result<Worker> {
    let quota = Quota {
        workers: 1,
        starts: 1,
        memory_bytes: memory,
        ..Quota::default()
    };
    let pool = WorkerPool::new(quota, quota)?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    // The parent authenticates the exact bytes sent over these private pipes.
    // No file path, registry URL or credential is a worker request.
    let worker = pool.spawn(0, &exe, Mode::Local, ProcessLimits::default(), memory)?;
    if worker.isolation().is_none() || worker.guest_sha256() != guest_digest() {
        return Err("restricted worker or matching guest unavailable".into());
    }
    Ok(worker)
}

pub(super) fn reply(mut result: Value, profile: Option<&str>) -> Result<()> {
    if let Some(profile) = profile {
        result["isolation"] = Value::String(profile.to_owned());
    }
    print(result)
}

pub(super) enum Runner {
    Local(Box<Session>),
    Child(Box<Worker>, Box<Admission>),
}

impl Runner {
    pub(super) fn open(
        archive: &[u8],
        policy: Policy,
        resume: Option<&[u8]>,
        isolated: bool,
    ) -> Result<Self> {
        if isolated {
            let mut worker = restricted(MEMORY)?;
            let admission = worker.open(archive, &policy, resume)?;
            Ok(Self::Child(Box::new(worker), Box::new(admission)))
        } else {
            let mut local = Session::new(archive, policy)?;
            if let Some(bytes) = resume {
                local.restore(serde_json::from_slice(bytes).map_err(|e| e.to_string())?)?;
            }
            Ok(Self::Local(Box::new(local)))
        }
    }

    pub(super) fn profile(&self) -> Option<&'static str> {
        match self {
            Self::Local(_) => None,
            Self::Child(worker, _) => worker.isolation(),
        }
    }
    pub(super) fn preparation(&self) -> &Usage {
        match self {
            Self::Local(session) => session.preparation(),
            Self::Child(_, admission) => &admission.usage,
        }
    }
    pub(super) fn invoke(&mut self, call: &Call) -> Result<Outcome> {
        match self {
            Self::Local(session) => session.invoke(&call.entry, &call.arguments),
            Self::Child(worker, _) => worker.propose(&call.entry, &call.arguments)?.accept(),
        }
    }

    // The isolated bench only needs a final checkpoint. Run and replay also
    // require one per observation so a divergent intermediate save is visible.
    pub(super) fn save(&mut self) -> Result<Cow<'_, Save>> {
        match self {
            Self::Local(session) => Ok(Cow::Borrowed(session.save())),
            Self::Child(worker, admission) => {
                let save: Save =
                    serde_json::from_slice(&worker.save()?).map_err(|e| e.to_string())?;
                if save.format != 1
                    || save.program_sha256 != admission.report.program_sha256
                    || save.package_sha256 != admission.report.package_sha256
                {
                    return Err("worker returned an incompatible checkpoint".into());
                }
                Ok(Cow::Owned(save))
            }
        }
    }
}
