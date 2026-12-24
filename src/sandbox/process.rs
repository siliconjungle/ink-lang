//! Optional supervised desktop host. The child runs exactly the same
//! package interpreter and authorization protocol as the web worker.
//! The installed CLI is trusted. A package never supplies its path or a
//! process command. Platforms without child processes can use Session.
#![doc = include_str!("../../docs/desktop-sandbox.md")]
use super::{
    composition::{self, Budget, Member, Plan},
    Event, Limits, Outcome, Policy, Report, Result, Usage,
};
use crate::package_registry::{Receipt, Trust};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeMap, marker::PhantomData, path::Path};

#[path = "../../sandbox/web/bridge.rs"]
mod bridge;
mod channel;
mod heap;
mod isolation;
mod pool;
mod wire;
pub use channel::ProcessLimits;
pub use heap::{AllocationStats, HeapUsage, WorkerHeap, ALLOCATION_STATS};
pub use pool::{Quota, WorkerPool};

/// The optional checkpoint occupies the third bounded IPC slot.
pub(crate) const SAVE_LIMIT: usize = bridge::CAP[2];

/// Bind a worker to a single trust mode for its lifetime.
pub enum Mode<'a> {
    Local,
    Registry(&'a Trust),
}

#[derive(Debug, Deserialize)]
pub struct Admission {
    pub report: Report,
    pub usage: Usage,
    pub provenance: Option<Receipt>,
    pub version: Option<u64>,
}
#[derive(Debug, Deserialize)]
pub struct CatalogStatus {
    pub sequence: u64,
    pub active: bool,
    pub expires: u64,
    pub signature: String,
}
#[derive(Debug, Deserialize)]
pub struct Status {
    pub version: u64,
    pub pending: usize,
    pub disabled: bool,
    pub reviewing: bool,
    pub faults: u32,
}
#[derive(Deserialize)]
struct Handshake {
    format: u32,
    local: bool,
    guest_sha256: String,
}

pub struct Worker {
    channel: channel::Channel,
    local: bool,
    ready: bool,
    guest: String,
}
impl Worker {
    /// Start a trusted executable with a cleared environment, private pipes,
    /// and a first, budgeted configuration exchange. This supervises the
    /// process without reducing its OS privileges. Use [WorkerPool::spawn]
    /// to require native restrictions and shared quotas.
    pub fn spawn(ink: &Path, mode: Mode<'_>, limits: ProcessLimits) -> Result<Self> {
        Self::launch(ink, mode, limits, None)
    }

    fn launch(
        ink: &Path,
        mode: Mode<'_>,
        limits: ProcessLimits,
        lease: Option<pool::Lease>,
    ) -> Result<Self> {
        let trust = match mode {
            Mode::Local => None,
            Mode::Registry(trust) => Some(trust),
        };
        let local = trust.is_none();
        let mut worker = Self {
            channel: channel::Channel::start(ink, limits, lease)?,
            local,
            ready: local,
            guest: String::new(),
        };
        let hello: Handshake = worker.send(
            json!({"op":"configure","local":local,"trust":trust}),
            &[],
            &[],
        )?;
        if hello.format != 1
            || hello.local != local
            || hello.guest_sha256.len() != 64
            || !hello.guest_sha256.bytes().all(|c| c.is_ascii_hexdigit())
        {
            return Err("incompatible sandbox worker".into());
        }
        worker.guest = hello.guest_sha256;
        Ok(worker)
    }
    pub fn guest_sha256(&self) -> &str {
        &self.guest
    }
    /// Device policy selected by the trusted launcher, if any.
    pub fn isolation(&self) -> Option<&'static str> {
        self.channel.isolation()
    }
    /// One budgeted exchange. Requested Rust heap bytes exclude driver,
    /// allocator and kernel overhead. They are separate from guest fuel.
    pub fn heap_usage(&mut self) -> Result<HeapUsage> {
        if self.isolation().is_none() {
            return Err("restricted worker required".into());
        }
        self.command(json!({"op":"heap"}))
    }
    pub fn closed(&self) -> bool {
        self.channel.closed()
    }
    pub fn close(&mut self) {
        self.channel.close()
    }
    pub fn remaining(&self) -> ProcessLimits {
        self.channel.remaining
    }
    /// Apply a tighter host scheduling window without replenishing spent
    /// resources. Idle host review time is excluded from active execution.
    pub fn restrict(&mut self, ceiling: ProcessLimits) {
        let budget = &mut self.channel.remaining;
        budget.request_timeout = budget.request_timeout.min(ceiling.request_timeout);
        budget.active_time = budget.active_time.min(ceiling.active_time);
        budget.exchanges = budget.exchanges.min(ceiling.exchanges);
        budget.traffic_bytes = budget.traffic_bytes.min(ceiling.traffic_bytes);
    }

    fn admitted(&self) -> Result<()> {
        if self.closed() {
            return Err("closed sandbox worker".into());
        }
        if !self.ready {
            return Err("fresh worker catalog required".into());
        }
        Ok(())
    }
    fn send<T: DeserializeOwned>(
        &mut self,
        command: impl Serialize,
        payload: &[u8],
        aux: &[u8],
    ) -> Result<T> {
        let bytes = wire::encode(command)?;
        wire::size([bytes.len(), payload.len(), aux.len()]).map_err(|e| e.to_string())?;
        let response = self
            .channel
            .exchange([bytes, payload.to_vec(), aux.to_vec()], wire::JSON)?;
        serde_json::from_slice(&response)
            .or_else(|e| self.channel.stop(format!("invalid worker response: {e}")))
    }
    fn command<T: DeserializeOwned>(&mut self, op: impl Serialize) -> Result<T> {
        self.send(op, &[], &[])
    }

    /// Supply a signed catalog and, after restart, the last accepted bytes
    /// and independently stored signature. Failed refresh blocks new work.
    pub fn refresh(
        &mut self,
        catalog: &[u8],
        previous: Option<(&[u8], &str)>,
    ) -> Result<CatalogStatus> {
        self.refresh_inner(catalog, previous, false)
    }
    /// Reuse the independently protected checkpoint subject to the stricter
    /// offline age cap. A rejected refresh suspends subsequent admission.
    pub fn refresh_offline(&mut self, saved: &[u8], signature: &str) -> Result<CatalogStatus> {
        self.refresh_inner(saved, Some((saved, signature)), true)
    }
    fn refresh_inner(
        &mut self,
        catalog: &[u8],
        previous: Option<(&[u8], &str)>,
        offline: bool,
    ) -> Result<CatalogStatus> {
        if self.local {
            return Err("a local worker has no catalog".into());
        }
        self.ready = false;
        let (prior, signature) = previous.map_or((&[][..], None), |(b, s)| (b, Some(s)));
        let status: CatalogStatus = self.send(
            json!({"op":"catalog","previous_signature":signature,"offline":offline}),
            catalog,
            prior,
        )?;
        self.ready = status.active;
        Ok(status)
    }
    pub fn inspect(&mut self, archive: &[u8], limits: &Limits) -> Result<Admission> {
        self.admitted()?;
        self.send(json!({"op":"inspect","limits":limits}), archive, &[])
    }
    /// Check a public plan using borrowed .inki bytes. This advisory result
    /// cannot grant access or replace verification of the actual packages.
    pub fn plan(
        &mut self,
        plan: &Plan,
        stages: &BTreeMap<String, &[u8]>,
        dependencies: &[&[u8]],
    ) -> Result<Value> {
        if self.closed() {
            return Err("closed sandbox worker".into());
        }
        if stages.len().saturating_add(dependencies.len()) > 160 {
            return Err("worker interface preview limit".into());
        }
        let mut payload = Vec::new();
        let mut interfaces = Vec::new();
        let files = stages
            .iter()
            .map(|(id, bytes)| (Some(id), *bytes))
            .chain(dependencies.iter().map(|&bytes| (None, bytes)));
        for (id, bytes) in files {
            if bytes.len() > (8 << 20) - payload.len() {
                return Err("worker interface preview limit".into());
            }
            payload.extend_from_slice(bytes);
            interfaces.push(json!({"id":id,"bytes":bytes.len()}));
        }
        self.send(
            json!({"op":"plan","plan":plan,"interfaces":interfaces}),
            &payload,
            &[],
        )
    }
    pub fn open(
        &mut self,
        archive: &[u8],
        policy: &Policy,
        save: Option<&[u8]>,
    ) -> Result<Admission> {
        self.admitted()?;
        self.send(
            json!({"op":"open","policy":policy}),
            archive,
            save.unwrap_or_default(),
        )
    }
    /// Open an independently pinned set of stages. All archives are framed
    /// separately, without a directory, a URL or executable host imports.
    pub fn compose(
        &mut self,
        plan: &Plan,
        members: BTreeMap<String, Member<'_>>,
        budget: Budget,
        save: Option<&[u8]>,
    ) -> Result<Value> {
        self.admitted()?;
        if members.is_empty() || members.len() > 4 {
            return Err("expected one to four worker members".into());
        }
        let mut bytes = vec![];
        let mut bindings = vec![];
        for (id, member) in members {
            let n = member.archive.len();
            if n > bridge::CAP[1] - bytes.len() {
                return Err("composition exceeds worker archive limit".into());
            }
            bytes.extend_from_slice(member.archive);
            bindings.push(json!({"id":id,"bytes":n,"policy":member.policy}));
        }
        self.send(
            json!({"op":"compose","plan":plan,"bindings":bindings,"budget":budget}),
            &bytes,
            save.unwrap_or_default(),
        )
    }

    pub fn propose(
        &mut self,
        entry: &str,
        arguments: &Value,
    ) -> Result<Review<'_, Outcome, Outcome>> {
        #[derive(Deserialize)]
        struct Proposal {
            ticket: u64,
            outcome: Outcome,
        }
        self.admitted()?;
        wire::depth(arguments, 64).map_err(|e| e.to_string())?;
        let proposal: Proposal = self.command(wire::Call::Propose { entry, arguments })?;
        Ok(Review::new(self, proposal.ticket, proposal.outcome))
    }
    pub fn step(
        &mut self,
        inputs: &BTreeMap<String, Value>,
    ) -> Result<Review<'_, BTreeMap<String, Outcome>, composition::Receipt>> {
        #[derive(Deserialize)]
        struct Proposal {
            ticket: u64,
            calls: BTreeMap<String, Outcome>,
        }
        self.admitted()?;
        for value in inputs.values() {
            wire::depth(value, 64).map_err(|e| e.to_string())?;
        }
        let proposal: Proposal = self.command(wire::Call::Step { inputs })?;
        Ok(Review::new(self, proposal.ticket, proposal.calls))
    }
    pub fn save(&mut self) -> Result<Vec<u8>> {
        self.channel
            .exchange([br#"{"op":"save"}"#.to_vec(), vec![], vec![]], wire::SAVE)
    }
    pub fn status(&mut self, member: Option<&str>) -> Result<Status> {
        self.command(json!({"op":"status","member":member}))
    }
    pub fn pending(&mut self, member: Option<&str>) -> Result<Vec<Event>> {
        self.admitted()?;
        self.command(json!({"op":"pending","member":member}))
    }
    pub fn acknowledge(&mut self, member: Option<&str>, commit: u64, position: u64) -> Result<()> {
        self.admitted()?;
        self.command::<bool>(json!({"op":"acknowledge","member":member,"commit":commit.to_string(),"position":position.to_string()})).map(drop)
    }
    pub fn disable(&mut self, member: Option<&str>) -> Result<()> {
        self.command::<bool>(json!({"op":"disable","member":member}))
            .map(drop)
    }
    pub fn recover(&mut self, member: Option<&str>) -> Result<()> {
        self.admitted()?;
        self.command::<bool>(json!({"op":"recover","member":member}))
            .map(drop)
    }
}

/// A review exclusively borrows its originating worker. Dropping a review
/// without acceptance rejects it. Publish only the returned receipt and
/// persist the subsequent save before acting on external effects.
#[must_use = "accept the validated proposal or reject it"]
pub struct Review<'a, T, R> {
    worker: &'a mut Worker,
    ticket: Option<u64>,
    preview: T,
    receipt: PhantomData<R>,
}
impl<'a, T, R> Review<'a, T, R> {
    fn new(worker: &'a mut Worker, ticket: u64, preview: T) -> Self {
        Self {
            worker,
            ticket: Some(ticket),
            preview,
            receipt: PhantomData,
        }
    }
    pub fn preview(&self) -> &T {
        &self.preview
    }
    pub fn restrict(&mut self, ceiling: ProcessLimits) {
        self.worker.restrict(ceiling);
    }
    pub fn refresh(
        &mut self,
        catalog: &[u8],
        prior: Option<(&[u8], &str)>,
    ) -> Result<CatalogStatus> {
        self.worker.refresh(catalog, prior)
    }
    pub fn reject(mut self) -> Result<()> {
        self.discard()
    }
    /// Terminate this child without sending a decision. Recover the last
    /// independently confirmed checkpoint in a freshly authorized process.
    pub fn abort(mut self) {
        self.ticket.take();
        self.worker.close();
    }
    pub fn accept(mut self) -> Result<R>
    where
        R: DeserializeOwned,
    {
        self.worker.admitted()?;
        let result = self
            .worker
            .command(json!({"op":"accept","ticket":self.ticket}))?;
        self.ticket = None;
        Ok(result)
    }
    fn discard(&mut self) -> Result<()> {
        if let Some(ticket) = self.ticket.take() {
            self.worker
                .command::<bool>(json!({"op":"reject","ticket":ticket}))?;
        }
        Ok(())
    }
}
impl<T, R> Drop for Review<'_, T, R> {
    fn drop(&mut self) {
        if self.ticket.is_some() && !self.worker.closed() {
            let _ = self.discard();
        }
    }
}

pub(super) fn serve(memory: Option<u64>) -> Result<()> {
    use std::{
        io,
        time::{SystemTime, UNIX_EPOCH},
    };
    if let Some(memory) = memory {
        // Install the native policy before reading even a frame header.
        // The launcher requires this exact banner before sending the first command.
        heap::usage(memory)?;
        isolation::enter(memory)?;
        wire::write_reply(
            &mut io::stdout().lock(),
            wire::JSON,
            isolation::PROFILE.as_bytes(),
        )
        .map_err(|e| e.to_string())?;
    }
    let mut host = bridge::Host::default();
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    while let Some([command, payload, aux]) =
        wire::read_request(&mut input).map_err(|e| e.to_string())?
    {
        if let Some(limit) = memory {
            if command == br#"{"op":"heap"}"# && payload.is_empty() && aux.is_empty() {
                let result = serde_json::to_vec(&heap::usage(limit)?).map_err(|e| e.to_string())?;
                wire::write_reply(&mut output, wire::JSON, &result).map_err(|e| e.to_string())?;
                continue;
            }
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_secs();
        let (kind, bytes) = match host.handle(&command, &payload, &aux, now) {
            Ok(bridge::Reply::Json(v)) => (wire::JSON, v),
            Ok(bridge::Reply::Save(v)) => (wire::SAVE, v),
            Err(message) => (
                wire::ERROR,
                message.chars().take(4096).collect::<String>().into_bytes(),
            ),
        };
        wire::write_reply(&mut output, kind, &bytes).map_err(|e| e.to_string())?;
    }
    Ok(())
}
