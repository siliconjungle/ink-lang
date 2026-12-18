//! Shared browser, Node and desktop worker protocol. The outer Wasm module
//! and the native child both host the metered interpreter and signed catalog
//! verifier. No downloaded byte goes to a platform code loader.
use crate::package_registry::{Receipt, Trust};
use crate::sandbox::*;
use serde::{Deserialize, Serialize};
use serde_json::json;
use serde_json::Value;
use std::collections::BTreeMap;
#[path = "authority.rs"]
mod authority;
#[cfg(target_arch = "wasm32")]
#[path = "delivery.rs"]
mod delivery;
#[cfg(target_arch = "wasm32")]
#[path = "field.rs"]
mod field;
#[path = "graph.rs"]
mod graph;
#[cfg(target_arch = "wasm32")]
#[path = "transfer.rs"]
mod transfer;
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
    #[cfg(target_arch = "wasm32")]
    OpenField {
        plan: crate::generation::plan::Plan,
        bindings: Vec<field::Binding>,
    },
    #[cfg(target_arch = "wasm32")]
    Generate {
        plan: crate::generation::plan::Plan,
        budget: usize,
        sha256: Option<String>,
    },
    #[cfg(target_arch = "wasm32")]
    OpenTransfer {
        config: transfer::Config,
        interfaces: Vec<usize>,
        bindings: Vec<transfer::Binding>,
    },
    #[cfg(target_arch = "wasm32")]
    Transfer {
        pin: String,
        roots: Vec<String>,
        preflight: bool,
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
    registry: authority::Registry,
    session: Option<Session>,
    graph: Option<Composition>,
    #[cfg(target_arch = "wasm32")]
    field: Option<crate::generation::plan::Prepared>,
    #[cfg(target_arch = "wasm32")]
    transfer: Option<transfer::Prepared>,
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
    fn check_input(&self, now: u64, bytes: &[u8], limits: &Limits) -> Result<Option<Receipt>> {
        self.check_slot(bytes, limits)?;
        self.registry
            .current(now)?
            .map(|v| v.verify_archive(bytes))
            .transpose()
    }
    fn check_slot(&self, bytes: &[u8], limits: &Limits) -> Result<()> {
        #[cfg(target_arch = "wasm32")]
        if self.transfer.is_some() {
            return Err("close the transfer worker before switching packages".into());
        }
        #[cfg(target_arch = "wasm32")]
        if self.field.is_some() {
            return Err("close the field worker before switching packages".into());
        }
        if self.session.is_some() || self.graph.is_some() {
            return Err("one package per worker or one composition, close before switching".into());
        }
        Self::limits(limits)?;
        if bytes.len() > limits.archive_bytes as usize {
            return Err("archive exceeds sandbox limit".into());
        }
        Ok(())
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
        if self.registry.trust.is_some() && now < self.registry.observed {
            self.registry.expires = 0;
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
        self.registry.observed = self.registry.observed.max(now);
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
                self.registry.trust = trust;
                encoded(json!({"format":1,"local":local,"guest_sha256":guest_digest()}))
            }
            Command::Catalog {
                previous_signature,
                offline,
            } => {
                // Retain the last head for rollback detection, but suspend
                // admission until a fresh verification has succeeded. This
                // applies even to callers using the transport directly.
                self.registry.expires = 0;
                let (reply, active) = self.registry.refresh(
                    payload,
                    aux,
                    previous_signature.as_deref(),
                    now,
                    offline,
                )?;
                if !active {
                    #[cfg(target_arch = "wasm32")]
                    {
                        self.field = None;
                        self.transfer = None;
                    }
                    if let Some(session) = &mut self.session {
                        session.disable();
                    }
                    if let Some(graph) = &mut self.graph {
                        for id in graph.description().order.clone() {
                            graph.disable(&id)?;
                        }
                    }
                }
                Ok(reply)
            }
            Command::Rotate {
                previous_signature,
                previous_bytes,
            } => {
                self.registry.expires = 0;
                self.registry.rotate(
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
                self.registry.digests = receipt.into_iter().map(|r| r.release.sha256).collect();
                self.session = Some(session);
                Ok(reply)
            }
            Command::Plan { plan, interfaces } => graph::preview(plan, interfaces, payload),
            #[cfg(target_arch = "wasm32")]
            Command::OpenField { plan, bindings } => self.open_field(now, plan, bindings, payload),
            #[cfg(target_arch = "wasm32")]
            Command::Generate {
                plan,
                budget,
                sha256,
            } => self.generate(now, plan, budget, sha256, aux),
            #[cfg(target_arch = "wasm32")]
            Command::OpenTransfer {
                config,
                interfaces,
                bindings,
            } => self.open_transfer(now, config, interfaces, bindings, payload, aux),
            #[cfg(target_arch = "wasm32")]
            Command::Transfer {
                pin,
                roots,
                preflight,
            } => self.transfer(now, pin, roots, payload, aux, preflight),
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
                self.registry.current(now)?;
                encoded(self.composition()?.propose(&inputs)?)
            }
            Command::Propose { entry, arguments } => {
                self.registry.current(now)?;
                let (ticket, outcome) = self.session()?.propose(&entry, &arguments)?;
                encoded(json!({"ticket":ticket,"outcome":outcome}))
            }
            Command::Accept { ticket } => {
                if let Err(error) = self.registry.current(now) {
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
                self.registry.current(now)?;
                encoded(&self.member(member.as_deref())?.save().pending)
            }
            Command::Acknowledge {
                commit,
                position,
                member,
            } => {
                self.registry.current(now)?;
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
                self.registry.current(now)?;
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
#[path = "abi.rs"]
mod abi;
