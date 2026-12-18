//! Reuse separately restricted generator processes across native edits.
//!
//! The host owns worker limits, the principal, policies, plan and checkpoint
//! digests. An algorithm supplies rows only. Each proposal starts from an
//! explicit checkpoint (or a new field), so a rejected edit cannot replace
//! the last accepted field. Keep external effects out of the review callback.

use super::{plan, Layer};
use crate::{
    package_registry::{AdmissionWindow, Client},
    sandbox::{
        process::{Mode, ProcessLimits, WorkerPool},
        Result,
    },
};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

pub use super::plan::{Generated, Output, Receipt};
pub use crate::sandbox::composition::Member;

/// The same process pool and host-assigned principal should be shared across
/// edits, retries and replacement sessions. Each instance gets its own OS
/// process and its own compiler guest. Never use a package-supplied path.
pub struct Workers<'a> {
    pub pool: &'a WorkerPool,
    pub principal: u64,
    pub executable: &'a Path,
    pub per_layer: usize,
    pub process_limits: ProcessLimits,
    pub memory_bytes: u64,
}

/// A fixed graph, algorithm set and grant. Moving the window or editing
/// inputs is cheap. Change the seed, graph, grant or catalog by admitting
/// another session. The session does not retain a registry transport.
pub struct Session {
    prepared: plan::Prepared,
    authority: Authority,
}

/// The receipt is the CLI's JSON line. The checkpoint is the exact portable
/// field, including private progress when the receipt has no output.
pub struct Accepted {
    pub receipt: Vec<u8>,
    pub checkpoint: Vec<u8>,
    pub checkpoint_sha256: String,
}

struct Authority {
    window: Option<AdmissionWindow>,
    observed: u64,
}

impl Authority {
    fn check(&mut self) -> Result<()> {
        if let Some(window) = &self.window {
            let now = window.current()?;
            if now < self.observed {
                return Err("registry clock moved backwards during generation".into());
            }
            self.observed = now;
        }
        Ok(())
    }
}

fn parse(data: &[u8]) -> Result<plan::Plan> {
    if data.len() > 2 << 20 {
        return Err("generation plan exceeds host byte limit".into());
    }
    serde_json::from_slice(data).map_err(|e| format!("generation plan: {e}"))
}

fn running(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        return Err("generation cancelled".into());
    }
    Ok(())
}

impl<'a> Workers<'a> {
    pub fn new(pool: &'a WorkerPool, principal: u64, executable: &'a Path) -> Self {
        Self {
            pool,
            principal,
            executable,
            per_layer: 1,
            process_limits: ProcessLimits::default(),
            memory_bytes: 512 << 20,
        }
    }

    /// Admit unsigned local drafts. For published packages use [Self::verified].
    pub fn local(&self, plan: &[u8], members: BTreeMap<Layer, Member<'_>>) -> Result<Session> {
        self.open(plan, members, None)
    }

    /// Check every archive against a single authenticated catalog before any
    /// compiler starts. Refresh the recipient's shared cache independently.
    /// A new head invalidates this session even if the same packages survive.
    pub fn verified(
        &self,
        client: &Client<'_>,
        plan: &[u8],
        members: BTreeMap<Layer, Member<'_>>,
    ) -> Result<Session> {
        self.open(plan, members, Some(client))
    }

    fn open(
        &self,
        plan: &[u8],
        members: BTreeMap<Layer, Member<'_>>,
        client: Option<&Client<'_>>,
    ) -> Result<Session> {
        if members.len() > plan::MAX_INSTANCES {
            return Err("too many generator bindings".into());
        }
        let plan = parse(plan)?;
        plan.check(members.keys().copied(), self.per_layer)?;
        let mut authority = Authority {
            window: client.map(Client::window),
            observed: 0,
        };
        authority.check()?;
        let mut receipts = BTreeMap::new();
        let mut bytes = 32usize << 20;
        let mut memory = 512u64 << 20;
        for (layer, member) in &members {
            let limits = &member.policy.limits;
            limits.validate()?;
            if member.archive.len() > bytes.min(limits.archive_bytes as usize) {
                return Err("generator archive budget exceeded".into());
            }
            bytes -= member.archive.len();
            memory = memory
                .checked_sub(u64::from(limits.memory_bytes) * self.per_layer as u64)
                .ok_or("aggregate generator memory limit exceeded")?;
            if let Some(client) = client {
                receipts.insert(layer.to_string(), client.verify_archive(member.archive)?);
            }
        }
        authority.check()?;
        let prepared = plan.prepare(
            members.keys().copied(),
            self.per_layer,
            true,
            client.map(|_| receipts),
            |algorithms, layer, entry| {
                let m = members.get(&layer).ok_or("missing generator binding")?;
                algorithms.isolated_package(
                    layer,
                    m.archive,
                    &m.policy,
                    entry,
                    self.per_layer,
                    || {
                        // The coordinator retains authority and rechecks it before
                        // delivery. No transport or credentials reach a child.
                        authority.check()?;
                        self.pool.spawn(
                            self.principal,
                            self.executable,
                            Mode::Local,
                            self.process_limits,
                            self.memory_bytes,
                        )
                    },
                )
            },
        )?;
        authority.check()?;
        Ok(Session {
            prepared,
            authority,
        })
    }
}

impl Session {
    /// Evaluate one bounded batch. Supply the prior checkpoint together with
    /// a digest from a separately trusted record. Never derive that digest
    /// from untrusted input. An interrupted request resumes with the same plan.
    ///
    /// The callback sees a bounded proposal. Return an error to discard it.
    /// Commit externally only after this function returns success. A refresh,
    /// cancellation or expiry during review can still prevent acceptance.
    pub fn generate(
        &mut self,
        plan: &[u8],
        budget: usize,
        resume: Option<(&[u8], &str)>,
        cancel: &AtomicBool,
        review: impl FnOnce(&Receipt<'_>) -> Result<()>,
    ) -> Result<Accepted> {
        running(cancel)?;
        self.authority.check()?;
        let mut sha256 = None;
        let proposal = self
            .prepared
            .run(parse(plan)?, budget, resume, true, cancel, |r| {
                running(cancel)?;
                self.authority.check()?;
                review(r)?;
                sha256 = r.checkpoint_sha256.clone();
                Ok(())
            })?;
        running(cancel)?;
        self.authority.check()?;
        Ok(Accepted {
            receipt: proposal.receipt,
            checkpoint: proposal.checkpoint.ok_or("missing generation checkpoint")?,
            checkpoint_sha256: sha256.ok_or("missing generation digest")?,
        })
    }
}

impl Accepted {
    /// Reuse the accepted bytes directly while this value is held by the host.
    pub fn resume(&self) -> (&[u8], &str) {
        (&self.checkpoint, &self.checkpoint_sha256)
    }
}
