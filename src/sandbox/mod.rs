//! Host-controlled, import-free execution of community source. The trusted
//! compiler and reference semantics run in a Wasmi instance. They cannot call
//! the host. Effects cross this boundary only as validated outbox data.
#[cfg(not(target_arch = "wasm32"))]
mod cli;
pub mod composition;
#[cfg(not(target_arch = "wasm32"))]
pub mod process;
mod machine;
mod protocol;
#[cfg(not(target_arch = "wasm32"))]
pub use cli::command;
use machine::Machine;
pub use machine::{available, guest_digest};
pub use protocol::{Entry, Event, Report, Rights};
use protocol::{Proposal, Request};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
pub type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Limits {
    pub compile_fuel: u64,
    pub call_fuel: u64,
    pub memory_bytes: u32,
    pub compile_allocation: u32,
    pub call_allocation: u32,
    pub archive_bytes: u32,
    pub argument_bytes: u32,
    pub result_bytes: u32,
    pub state_bytes: u32,
    pub events_per_call: u32,
    pub pending_events: u32,
    pub pending_bytes: u32,
    pub disable_after: u32,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            compile_fuel: 500_000_000,
            call_fuel: 30_000_000,
            memory_bytes: 32 << 20,
            compile_allocation: 96 << 20,
            call_allocation: 16 << 20,
            archive_bytes: 8 << 20,
            argument_bytes: 64 << 10,
            result_bytes: 128 << 10,
            state_bytes: 1 << 20,
            events_per_call: 32,
            pending_events: 256,
            pending_bytes: 1 << 20,
            disable_after: 3,
        }
    }
}
impl Limits {
    pub(crate) fn validate(&self) -> Result<()> {
        if self.compile_fuel == 0
            || self.call_fuel == 0
            || self.memory_bytes > 512 << 20
            || self.archive_bytes > 32 << 20
            || self.argument_bytes > 4 << 20
            || self.result_bytes > 8 << 20
            || self.state_bytes > 16 << 20
            || self.pending_events > 4096
            || self.pending_bytes > 16 << 20
            || self.events_per_call > 4096
            || self.disable_after == 0
            || self.call_allocation == 0
            || self.compile_allocation == 0
        {
            return Err("invalid sandbox host limits".into());
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct EventRule {
    pub max_bytes: u32,
    /// Inclusive integer constraints at JSON pointers. A missing value fails.
    #[serde(default)]
    pub integers: BTreeMap<String, [i64; 2]>,
}
impl EventRule {
    fn validate(&self, event: &Event) -> Result<()> {
        if byte_len(&event.value)? > self.max_bytes as usize {
            return Err(format!("{} payload exceeds host limit", event.channel));
        }
        for (ptr, [lo, hi]) in &self.integers {
            let ok = event
                .value
                .pointer(ptr)
                .and_then(Value::as_i64)
                .is_some_and(|v| v >= *lo && v <= *hi);
            if !ok {
                return Err(format!(
                    "{} violates integer constraint {ptr}",
                    event.channel
                ));
            }
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    /// An expected canonical archive digest supplied by the host.
    pub package_sha256: String,
    pub entries: BTreeMap<String, Rights>,
    #[serde(default)]
    pub channels: BTreeMap<String, EventRule>,
    #[serde(default)]
    pub limits: Limits,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Usage {
    pub fuel: u64,
    pub allocated: u32,
    pub memory: usize,
    pub reply_bytes: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Save {
    pub format: u32,
    pub package_sha256: String,
    pub program_sha256: String,
    pub version: u64,
    pub checkpoint: Vec<u8>,
    pub pending: Vec<Event>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Outcome {
    pub result: Value,
    pub committed: bool,
    pub version: u64,
    pub events: Vec<Event>,
    pub usage: Usage,
}
fn byte_len<T: Serialize>(v: &T) -> Result<usize> {
    Ok(serde_json::to_vec(v).map_err(|e| e.to_string())?.len())
}
fn admit<T: serde::de::DeserializeOwned>(
    archive: &[u8],
    limits: &Limits,
    method: &str,
) -> Result<(Machine, T, Usage)> {
    limits.validate()?;
    if archive.len() > limits.archive_bytes as usize {
        return Err("archive exceeds sandbox limit".into());
    }
    let mut machine = Machine::new(limits)?;
    let (report, usage) = machine.call::<T>(
        method,
        archive,
        limits.compile_fuel,
        limits.compile_allocation,
        2 << 20,
    )?;
    Ok((machine, report, usage))
}
fn prepare(archive: &[u8], limits: &Limits) -> Result<(Machine, Report, Usage)> {
    let (machine, report, usage) = admit::<Report>(archive, limits, "prepare")?;
    if report.format != 1 {
        return Err("invalid sandbox report format".into());
    }
    Ok((machine, report, usage))
}
/// Inspect an untrusted byte string. Never deserialize a package on the host.
pub fn inspect(archive: &[u8], limits: &Limits) -> Result<(Report, Usage)> {
    let (_, report, usage) = prepare(archive, limits)?;
    Ok((report, usage))
}

// The candidate machine is private to the session while an external host
// reviews an operation. The visible save remains the last accepted value.
struct PendingCall {
    outcome: Outcome,
    checkpoint: Vec<u8>,
    pending: Vec<Event>,
}
pub struct Session {
    archive: Vec<u8>,
    machine: Option<Machine>,
    report: Report,
    policy: Policy,
    preparation: Usage,
    save: Save,
    faults: u32,
    disabled: bool,
    ticket: u64,
    review: Option<PendingCall>,
}
impl Session {
    pub fn new(archive: &[u8], policy: Policy) -> Result<Self> {
        let (machine, report, preparation) = prepare(archive, &policy.limits)?;
        Self::from_admission(archive, policy, machine, report, preparation)
    }
    fn from_admission(
        archive: &[u8],
        policy: Policy,
        machine: Machine,
        report: Report,
        preparation: Usage,
    ) -> Result<Self> {
        if report.format != 1 {
            return Err("invalid sandbox report format".into());
        }
        if policy.package_sha256 != report.package_sha256 {
            return Err("archive does not match host pin".into());
        }
        let save = Save {
            format: 1,
            package_sha256: report.package_sha256.clone(),
            program_sha256: report.program_sha256.clone(),
            version: 0,
            checkpoint: vec![],
            pending: vec![],
        };
        Ok(Self {
            archive: archive.to_vec(),
            machine: Some(machine),
            report,
            policy,
            preparation,
            save,
            faults: 0,
            disabled: false,
            ticket: 0,
            review: None,
        })
    }
    pub fn preparation(&self) -> &Usage {
        &self.preparation
    }
    pub fn report(&self) -> &Report {
        &self.report
    }
    pub fn save(&self) -> &Save {
        &self.save
    }
    pub fn reviewing(&self) -> bool {
        self.review.is_some()
    }
    pub fn disabled(&self) -> bool {
        self.disabled
    }
    pub fn faults(&self) -> u32 {
        self.faults
    }
    pub fn disable(&mut self) {
        self.review = None;
        self.disabled = true;
        self.machine = None;
    }
    pub fn recover(&mut self) -> Result<()> {
        self.idle()?;
        self.restart()?;
        self.disabled = false;
        self.faults = 0;
        Ok(())
    }
    fn restart(&mut self) -> Result<()> {
        let (mut machine, report, usage) = prepare(&self.archive, &self.policy.limits)?;
        if report != self.report {
            return Err("changed sandbox report on recovery".into());
        }
        Self::reload(&mut machine, &self.save, &self.policy.limits)?;
        self.machine = Some(machine);
        self.preparation = usage;
        Ok(())
    }
    fn reload(candidate: &mut Machine, save: &Save, limits: &Limits) -> Result<()> {
        if !save.checkpoint.is_empty() {
            let (version, _) = candidate.call::<u64>(
                "validate_state",
                &save.checkpoint,
                limits.call_fuel,
                limits.call_allocation,
                4096,
            )?;
            if version != save.version {
                return Err("save version mismatch".into());
            }
        }
        Ok(())
    }
    fn validate_event(&self, event: &Event) -> Result<()> {
        self.policy
            .channels
            .get(&event.channel)
            .ok_or_else(|| format!("unapproved event channel {}", event.channel))?
            .validate(event)
    }
    /// Restore a host-owned save only after the guest validates the exact
    /// program-bound snapshot. Recheck pending events before offering them.
    pub fn restore(&mut self, save: Save) -> Result<()> {
        self.idle()?;
        self.validate_save(&save)?;
        // Use a separate instance so a failed restore cannot poison the live VM.
        let limits = &self.policy.limits;
        let (mut candidate, report, usage) = prepare(&self.archive, limits)?;
        if report != self.report {
            return Err("changed guest report".into());
        }
        Self::reload(&mut candidate, &save, limits)?;
        self.machine = Some(candidate);
        self.save = save;
        self.preparation = usage;
        Ok(())
    }
    fn validate_save(&self, save: &Save) -> Result<()> {
        let limits = &self.policy.limits;
        if self.disabled
            || save.format != 1
            || save.program_sha256 != self.report.program_sha256
            || save.package_sha256 != self.report.package_sha256
            || save.checkpoint.len() > limits.state_bytes as usize
            || save.pending.len() > limits.pending_events as usize
            || byte_len(&save.pending)? > limits.pending_bytes as usize
            || (save.version == 0) != save.checkpoint.is_empty()
        {
            return Err("incompatible or oversized sandbox save".into());
        }
        let mut last = None;
        for event in &save.pending {
            if event.commit == 0
                || event.commit > save.version
                || last.is_some_and(|k| k >= (event.commit, event.position))
                || !self.report.entries.iter().any(|(name, d)| {
                    d.requires.emits.contains(&event.channel)
                        && self
                            .policy
                            .entries
                            .get(name)
                            .is_some_and(|p| p.emits.contains(&event.channel))
                })
            {
                return Err("invalid pending event provenance or order".into());
            }
            self.validate_event(event)?;
            last = Some((event.commit, event.position));
        }
        Ok(())
    }
    /// The receiver acknowledges only after delivery. It must deduplicate
    /// by the host's instance ID plus commit and position.
    pub fn acknowledge(&mut self, commit: u64, position: u64) -> Result<()> {
        self.idle()?;
        let index = self
            .save
            .pending
            .iter()
            .position(|e| (e.commit, e.position) == (commit, position))
            .ok_or("unknown outbox cursor")?;
        self.save.pending.drain(..=index);
        Ok(())
    }
    pub fn invoke(&mut self, entry: &str, arguments: &Value) -> Result<Outcome> {
        self.invoke_validated(entry, arguments, |_| Ok(()))
    }
    /// Supply a side-effect-free host predicate for domain-specific rules.
    /// Deliver only from save().pending after persisting the accepted save.
    pub fn invoke_validated(
        &mut self,
        entry: &str,
        arguments: &Value,
        validate: impl Fn(&Event) -> Result<()>,
    ) -> Result<Outcome> {
        let review = self.stage_call(entry, arguments, validate)?;
        Ok(self.publish(review))
    }
    fn idle(&self) -> Result<()> {
        if self.review.is_some() {
            return Err("sandbox proposal awaits review".into());
        }
        Ok(())
    }
    /// Run checks and return a preview for an asynchronous host. The ticket
    /// is unique within this session. No effects are deliverable from a preview.
    pub fn propose(&mut self, entry: &str, arguments: &Value) -> Result<(u64, &Outcome)> {
        let ticket = self
            .ticket
            .checked_add(1)
            .ok_or("sandbox review ticket exhausted")?;
        let proposal = self.stage_call(entry, arguments, |_| Ok(()))?;
        self.ticket = ticket;
        let preview = &self.review.insert(proposal).outcome;
        Ok((ticket, preview))
    }
    fn take_proposal(&mut self, ticket: u64) -> Result<PendingCall> {
        if self.ticket != ticket {
            return Err("stale sandbox review ticket".into());
        }
        self.review
            .take()
            .ok_or_else(|| "no pending sandbox proposal".into())
    }
    /// Finalize one reviewed transition. Persist the save before delivery.
    pub fn accept(&mut self, ticket: u64) -> Result<Outcome> {
        let proposal = self.take_proposal(ticket)?;
        Ok(self.publish(proposal))
    }
    /// Drop the candidate, keep the accepted save, and account for a fault.
    pub fn reject(&mut self, ticket: u64) -> Result<()> {
        self.take_proposal(ticket)?;
        self.reject_invocation();
        Ok(())
    }
    fn publish(&mut self, candidate: PendingCall) -> Outcome {
        if candidate.outcome.committed {
            self.save.pending = candidate.pending;
            self.save.checkpoint = candidate.checkpoint;
            self.save.version = candidate.outcome.version;
        }
        self.faults = 0;
        candidate.outcome
    }
    fn authorized(&self, entry: &str) -> Result<&Entry> {
        self.idle()?;
        if self.disabled {
            return Err("sandbox disabled".into());
        }
        let declaration = self
            .report
            .entries
            .get(entry)
            .ok_or("private or unknown package entry")?;
        let grant = self.policy.entries.get(entry).ok_or("host denied entry")?;
        let required = &declaration.requires;
        if !required.reads.is_subset(&grant.reads)
            || !required.writes.is_subset(&grant.writes)
            || !required.emits.is_subset(&grant.emits)
            || required
                .emits
                .iter()
                .any(|n| !self.policy.channels.contains_key(n))
        {
            return Err("checked effects exceed the host grant".into());
        }
        Ok(declaration)
    }
    fn stage_call(
        &mut self,
        entry: &str,
        arguments: &Value,
        validate: impl Fn(&Event) -> Result<()>,
    ) -> Result<PendingCall> {
        let declaration = self.authorized(entry)?.clone();
        if !arguments.is_array()
            || byte_len(arguments)? > self.policy.limits.argument_bytes as usize
        {
            return Err("expected bounded argument array".into());
        }
        // A trusted validator may unwind. Count this as a failed invocation
        // even if its caller catches the panic. Discard the candidate and
        // propagate the original panic to the host after fault accounting.
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.try_call(entry, arguments, &declaration, validate)
        })) {
            Ok(Ok(outcome)) => Ok(outcome),
            Ok(Err(error)) => {
                self.reject_invocation();
                Err(error)
            }
            Err(payload) => {
                self.reject_invocation();
                std::panic::resume_unwind(payload)
            }
        }
    }
    fn reject_invocation(&mut self) {
        // A trap can interrupt the allocator. Never reuse this instance.
        self.machine = None;
        self.faults = self.faults.saturating_add(1);
        if self.faults >= self.policy.limits.disable_after {
            self.disable();
        }
    }
    fn try_call(
        &mut self,
        entry: &str,
        arguments: &Value,
        declaration: &Entry,
        validate: impl Fn(&Event) -> Result<()>,
    ) -> Result<PendingCall> {
        if self.machine.is_none() {
            self.restart()?;
        }
        let l = &self.policy.limits;
        let pure = declaration.kind == "fn";
        let request = Request {
            entry: entry.into(),
            arguments: arguments.clone(),
            state_limit: l.state_bytes,
        };
        let bytes = serde_json::to_vec(&request).map_err(|e| e.to_string())?;
        // The snapshot uses a JSON byte array (at most four bytes per octet).
        let cap =
            4096 + l.result_bytes as usize + 4 * l.state_bytes as usize + l.pending_bytes as usize;
        // Take ownership across the speculative call. Even an unwinding host
        // predicate cannot leave an unaccepted guest accessible to the session.
        let mut candidate = self.machine.take().ok_or("missing sandbox guest")?;
        let (proposal, usage) =
            candidate.call::<Proposal>("invoke", &bytes, l.call_fuel, l.call_allocation, cap)?;
        if byte_len(&proposal.result)? > l.result_bytes as usize {
            return Err("result byte limit exceeded".into());
        }
        if proposal.committed {
            if declaration.kind != "change"
                || Some(proposal.version) != self.save.version.checked_add(1)
                || proposal.checkpoint.is_empty()
                || proposal.checkpoint.len() > l.state_bytes as usize
            {
                return Err("invalid proposed transition".into());
            }
        } else if !proposal.events.is_empty()
            || !proposal.checkpoint.is_empty()
            || (!pure && proposal.version != self.save.version)
        {
            return Err("uncommitted transition leaked changes".into());
        }
        if proposal.events.len() > l.events_per_call as usize
            || self.save.pending.len() + proposal.events.len() > l.pending_events as usize
        {
            return Err("event count limit exceeded".into());
        }
        for (i, event) in proposal.events.iter().enumerate() {
            if event.commit != proposal.version
                || event.position != i as u64
                || !declaration.requires.emits.contains(&event.channel)
            {
                return Err("event outside checked effects or out of order".into());
            }
            self.validate_event(event)?;
            validate(event)?;
        }
        let mut pending = vec![];
        if proposal.committed {
            pending = self.save.pending.clone();
            pending.extend(proposal.events.iter().cloned());
            if byte_len(&pending)? > l.pending_bytes as usize {
                return Err("pending event byte limit exceeded".into());
            }
        }
        let version = if proposal.committed {
            proposal.version
        } else {
            self.save.version
        };
        self.machine = Some(candidate);
        Ok(PendingCall {
            checkpoint: proposal.checkpoint,
            pending,
            outcome: Outcome {
                committed: proposal.committed,
                result: proposal.result,
                version,
                events: proposal.events,
                usage,
            },
        })
    }
}
