//! Shared browser, Node and desktop worker protocol. The outer Wasm module
//! and the native child both host the metered interpreter and signed catalog
//! verifier. No downloaded byte goes to a platform code loader.
use crate::package_registry::{
    AuthorityRotation, Receipt, SignedCatalog, Trust, VerifiedCatalog, MAX_CATALOG,
};
use crate::sandbox::*;
use serde::{Deserialize, Serialize};
use serde_json::json;
use serde_json::Value;
use std::collections::BTreeMap;
#[path = "graph.rs"]
mod graph;
use composition::{Budget, Composition, Plan};

pub(super) const CAP: [usize; 3] = [6 << 20, 16 << 20, 24 << 20];

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    Configure {
        local: bool,
        trust: Option<Trust>,
    },
    Catalog {
        previous_signature: Option<String>,
        #[serde(default)]
        offline: bool,
    },
    Rotate {
        previous_signature: Option<String>,
        previous_bytes: usize,
    },
    Inspect {
        limits: Option<Limits>,
    },
    Open {
        policy: Policy,
    },
    Plan {
        plan: Plan,
        interfaces: Vec<graph::PublicFile>,
    },
    Compose {
        plan: Plan,
        bindings: Vec<graph::Binding>,
        budget: Option<Budget>,
    },
    Propose {
        entry: String,
        arguments: Value,
    },
    Step {
        inputs: BTreeMap<String, Value>,
    },
    Accept {
        ticket: u64,
    },
    Reject {
        ticket: u64,
    },
    Save,
    Status {
        member: Option<String>,
    },
    Pending {
        member: Option<String>,
    },
    Recover {
        member: Option<String>,
    },
    Disable {
        member: Option<String>,
    },
    Acknowledge {
        commit: String,
        position: String,
        member: Option<String>,
    },
}
#[derive(Default)]
pub(super) struct Host {
    configured: bool,
    trust: Option<Trust>,
    catalog: Option<VerifiedCatalog>,
    expires: u64,
    observed: u64,
    digests: Vec<String>,
    session: Option<Session>,
    graph: Option<Composition>,
}
pub(super) enum Reply {
    Json(Vec<u8>),
    Save(Vec<u8>),
}
fn encoded(value: impl Serialize) -> Result<Reply> {
    serde_json::to_vec(&value)
        .map(Reply::Json)
        .map_err(|e| e.to_string())
}
impl Host {
    fn limits(l: &Limits) -> Result<()> {
        l.validate()?;
        // The outer Wasm instance and the inner guest have separate limits.
        if l.memory_bytes > 96 << 20
            || l.state_bytes > 4 << 20
            || l.pending_bytes > 4 << 20
            || l.result_bytes > 4 << 20
            || l.archive_bytes > 16 << 20
        {
            return Err("requested limits exceed the worker profile".into());
        }
        Ok(())
    }
    fn current(&self, now: u64) -> Result<Option<&VerifiedCatalog>> {
        if self.trust.is_none() {
            return Ok(None);
        }
        let verified = self.catalog.as_ref().ok_or("verified catalog required")?;
        if now >= self.expires || now < verified.snapshot().catalog.issued {
            return Err("catalog expired or clock changed".into());
        }
        for digest in &self.digests {
            verified.pinned(digest)?;
        }
        Ok(Some(verified))
    }
    fn check_input(&self, now: u64, bytes: &[u8], limits: &Limits) -> Result<Option<Receipt>> {
        if self.session.is_some() || self.graph.is_some() {
            return Err("one package per worker or one composition, close before switching".into());
        }
        Self::limits(limits)?;
        if bytes.len() > limits.archive_bytes as usize {
            return Err("archive exceeds sandbox limit".into());
        }
        self.current(now)?
            .map(|v| v.verify_archive(bytes))
            .transpose()
    }
    fn refresh(
        &mut self,
        bytes: &[u8],
        previous: &[u8],
        previous_signature: Option<&str>,
        now: u64,
        offline: bool,
    ) -> Result<Reply> {
        let trust = self.trust.as_ref().ok_or("local preview has no registry")?;
        let cached;
        let trust = if offline {
            if bytes != previous || previous_signature.is_none() {
                return Err("offline reuse requires the saved signed checkpoint".into());
            }
            cached = trust.offline()?;
            &cached
        } else {
            trust
        };
        let old = if previous.is_empty() {
            None
        } else {
            Some(SignedCatalog::from_bytes(previous)?)
        };
        if old.as_ref().map(|s| s.signature.as_str()) != previous_signature {
            return Err("inconsistent catalog checkpoint".into());
        }
        let verified = SignedCatalog::from_bytes(bytes)?.verify(trust, now, old.as_ref())?;
        if let Some(c) = &self.catalog {
            verified.snapshot().progresses(c.snapshot())?;
        }
        let active = self.digests.iter().all(|id| verified.pinned(id).is_ok());
        if !active {
            if let Some(session) = &mut self.session {
                session.disable();
            }
            if let Some(graph) = &mut self.graph {
                for id in graph.description().order.clone() {
                    graph.disable(&id)?;
                }
            }
        }
        let head = &verified.snapshot().catalog;
        self.expires = head
            .expires
            .min(head.issued.saturating_add(trust.max_age_seconds));
        let reply = encoded(
            json!({"sequence":head.sequence,"active":active,"expires":self.expires,
            "signature":verified.snapshot().signature,"observed":now}),
        )?;
        self.catalog = Some(verified);
        Ok(reply)
    }
    fn rotate(
        &self,
        bytes: &[u8],
        aux: &[u8],
        len: usize,
        signature: Option<&str>,
        now: u64,
    ) -> Result<Reply> {
        let trust = self.trust.as_ref().ok_or("local preview has no registry")?;
        if len > MAX_CATALOG || len > aux.len() || aux.len() - len > MAX_CATALOG {
            return Err("rotation checkpoint size".into());
        }
        let (before, head) = aux.split_at(len);
        let old = (!before.is_empty())
            .then(|| SignedCatalog::from_bytes(before))
            .transpose()?;
        if old.as_ref().map(|s| s.signature.as_str()) != signature {
            return Err("inconsistent catalog checkpoint".into());
        }
        if let Some(active) = &self.catalog {
            old.as_ref()
                .ok_or("missing rotation checkpoint")?
                .progresses(active.snapshot())?;
        }
        let head = (!head.is_empty())
            .then(|| SignedCatalog::from_bytes(head))
            .transpose()?;
        let rotation = AuthorityRotation::from_bytes(bytes)?;
        let (policy, verified) = rotation.verify(trust, now, old.as_ref(), head.as_ref())?;
        encoded(json!({"trust":policy,"head":verified.snapshot(),"observed":now}))
    }
    fn session(&mut self) -> Result<&mut Session> {
        self.session
            .as_mut()
            .ok_or_else(|| "open a sandbox package first".into())
    }
    pub(super) fn handle(
        &mut self,
        request: &[u8],
        payload: &[u8],
        aux: &[u8],
        now: u64,
    ) -> Result<Reply> {
        let command: Command =
            serde_json::from_slice(request).map_err(|e| format!("sandbox worker protocol: {e}"))?;
        if !self.configured && !matches!(command, Command::Configure { .. }) {
            return Err("configure a sandbox worker first".into());
        }
        if self.trust.is_some() && now < self.observed {
            self.expires = 0;
            if !matches!(
                command,
                Command::Save
                    | Command::Reject { .. }
                    | Command::Status { .. }
                    | Command::Disable { .. }
            ) {
                return Err("registry clock moved backwards".into());
            }
        }
        self.observed = self.observed.max(now);
        match command {
            Command::Configure { local, trust } => {
                if self.configured || local == trust.is_some() {
                    return Err("choose one immutable local or registry mode".into());
                }
                if !available() {
                    return Err("sandbox guest missing".into());
                }
                if let Some(settings) = &trust {
                    settings.validate()?;
                    if settings.signature_workers != 1 {
                        return Err("choose one signature thread in a sandbox worker".into());
                    }
                }
                self.configured = true;
                self.trust = trust;
                encoded(json!({"format":1,"local":local,"guest_sha256":guest_digest()}))
            }
            Command::Catalog {
                previous_signature,
                offline,
            } => {
                // Retain the last head for rollback detection, but suspend
                // admission until a fresh verification has succeeded. This
                // applies even to callers using the transport directly.
                self.expires = 0;
                self.refresh(payload, aux, previous_signature.as_deref(), now, offline)
            }
            Command::Rotate {
                previous_signature,
                previous_bytes,
            } => {
                self.expires = 0;
                self.rotate(
                    payload,
                    aux,
                    previous_bytes,
                    previous_signature.as_deref(),
                    now,
                )
            }
            Command::Inspect { limits } => {
                let limits = limits.unwrap_or_default();
                let receipt = self.check_input(now, payload, &limits)?;
                let (report, usage) = inspect(payload, &limits)?;
                encoded(json!({"report":report,"usage":usage,"provenance":receipt}))
            }
            Command::Open { policy } => {
                let receipt = self.check_input(now, payload, &policy.limits)?;
                let mut session = Session::new(payload, policy)?;
                if !aux.is_empty() {
                    let save = serde_json::from_slice(aux).map_err(|_| "invalid host save")?;
                    session.restore(save)?;
                }
                let reply = encoded(
                    json!({"report":session.report(),"usage":session.preparation(),"provenance":receipt,
                    "version":session.save().version}),
                )?;
                self.digests = receipt.into_iter().map(|r| r.release.sha256).collect();
                self.session = Some(session);
                Ok(reply)
            }
            Command::Plan { plan, interfaces } => graph::preview(plan, interfaces, payload),
            Command::Compose {
                plan,
                bindings,
                budget,
            } => self.compose(
                now,
                plan,
                bindings,
                budget.unwrap_or_default(),
                payload,
                aux,
            ),
            Command::Step { inputs } => {
                self.current(now)?;
                encoded(self.composition()?.propose(&inputs)?)
            }
            Command::Propose { entry, arguments } => {
                self.current(now)?;
                let (ticket, outcome) = self.session()?.propose(&entry, &arguments)?;
                encoded(json!({"ticket":ticket,"outcome":outcome}))
            }
            Command::Accept { ticket } => {
                if let Err(error) = self.current(now) {
                    let _ = self.reject(ticket);
                    return Err(error);
                }
                if let Some(graph) = &mut self.graph {
                    encoded(graph.accept(ticket)?)
                } else {
                    encoded(self.session()?.accept(ticket)?)
                }
            }
            Command::Reject { ticket } => {
                self.reject(ticket)?;
                encoded(true)
            }
            Command::Save => if let Some(graph) = &self.graph {
                serde_json::to_vec(&graph.checkpoint())
            } else {
                serde_json::to_vec(self.session()?.save())
            }
            .map(|mut bytes| {
                // The native CLI writes one newline after the compact value.
                bytes.push(10);
                Reply::Save(bytes)
            })
            .map_err(|e| e.to_string()),
            Command::Status { member } => {
                let reviewing = self.graph.as_ref().is_some_and(Composition::reviewing);
                let s = self.member(member.as_deref())?;
                encoded(
                    json!({"version":s.save().version,"pending":s.save().pending.len(),"disabled":s.disabled(),
                    "reviewing":reviewing || s.reviewing(),"faults":s.faults()}),
                )
            }
            Command::Pending { member } => {
                self.current(now)?;
                encoded(&self.member(member.as_deref())?.save().pending)
            }
            Command::Acknowledge {
                commit,
                position,
                member,
            } => {
                self.current(now)?;
                let commit = commit.parse().map_err(|_| "bad commit cursor")?;
                let position = position.parse().map_err(|_| "bad position cursor")?;
                match member {
                    Some(id) => self.composition()?.acknowledge(&id, commit, position)?,
                    None => self.session()?.acknowledge(commit, position)?,
                }
                encoded(true)
            }
            Command::Disable { member } => {
                match member {
                    Some(id) => self.composition()?.disable(&id)?,
                    None => self.session()?.disable(),
                }
                encoded(true)
            }
            Command::Recover { member } => {
                self.current(now)?;
                match member {
                    Some(id) => self.composition()?.recover(&id)?,
                    None => self.session()?.recover()?,
                }
                encoded(true)
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod abi {
    use super::*;
    use std::cell::RefCell;
    #[derive(Default)]
    struct State {
        host: Host,
        slots: [Vec<u8>; 3],
        output: Vec<u8>,
    }
    thread_local! {static STATE:RefCell<State>=RefCell::new(State::default());}
    // Each buffer belongs to this instance. JS must copy bytes before the
    // next call, which may grow linear memory. No host-provided pointer is used.
    #[no_mangle]
    pub extern "C" fn ink_reserve(index: usize, len: usize) -> usize {
        if index >= CAP.len() || len > CAP[index] {
            return 0;
        }
        STATE.with(|s| {
            let mut state = s.borrow_mut();
            let bytes = &mut state.slots[index];
            bytes.clear();
            if bytes.try_reserve_exact(len).is_err() {
                return 0;
            }
            bytes.resize(len, 0);
            bytes.as_mut_ptr() as usize
        })
    }
    #[no_mangle]
    pub extern "C" fn ink_dispatch(now: u64) -> u32 {
        STATE.with(|s| {
            let mut state = s.borrow_mut();
            let State {
                host,
                slots,
                output,
            } = &mut *state;
            let (kind, value) = match host.handle(&slots[0], &slots[1], &slots[2], now) {
                Ok(Reply::Json(bytes)) => (1, bytes),
                Ok(Reply::Save(bytes)) => (2, bytes),
                Err(e) => (0, e.chars().take(4096).collect::<String>().into_bytes()),
            };
            for buf in slots {
                if buf.capacity() > 1 << 20 {
                    *buf = Vec::new()
                } else {
                    buf.clear()
                }
            }
            *output = value;
            kind
        })
    }
    #[no_mangle]
    pub extern "C" fn ink_response_ptr() -> usize {
        STATE.with(|s| s.borrow().output.as_ptr() as usize)
    }
    #[no_mangle]
    pub extern "C" fn ink_response_len() -> usize {
        STATE.with(|s| s.borrow().output.len())
    }
}
