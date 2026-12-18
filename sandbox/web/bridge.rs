//! Import-free worker protocol. The outer Wasm module hosts the same metered
//! interpreter and signed catalog verifier as the CLI. No downloaded byte is
//! passed to a platform WebAssembly compiler or a JavaScript evaluator.
use crate::package_registry::{Receipt, SignedCatalog, Trust, VerifiedCatalog};
use crate::sandbox::*;
use serde::{Deserialize, Serialize};
use serde_json::json;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    Configure { local: bool, trust: Option<Trust> },
    Catalog { previous_signature: Option<String> },
    Inspect { limits: Option<Limits> },
    Open { policy: Policy },
    Propose { entry: String, arguments: Value },
    Accept { ticket: u64 },
    Reject { ticket: u64 },
    Save,
    Status,
    Pending,
    Recover,
    Disable,
    Acknowledge { commit: String, position: String },
}
#[derive(Default)]
struct Host {
    configured: bool,
    trust: Option<Trust>,
    catalog: Option<VerifiedCatalog>,
    expires: u64,
    digest: Option<String>,
    session: Option<Session>,
}
enum Reply {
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
            return Err("requested limits exceed the web host profile".into());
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
        if let Some(digest) = &self.digest {
            verified.pinned(digest)?;
        }
        Ok(Some(verified))
    }
    fn check_input(&self, now: u64, bytes: &[u8], limits: &Limits) -> Result<Option<Receipt>> {
        if self.session.is_some() {
            return Err("one package per worker, close before switching".into());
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
    ) -> Result<Reply> {
        let trust = self.trust.as_ref().ok_or("local preview has no registry")?;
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
        let active = self
            .digest
            .as_ref()
            .is_none_or(|id| verified.pinned(id).is_ok());
        if !active {
            if let Some(session) = &mut self.session {
                session.disable();
            }
        }
        let head = &verified.snapshot().catalog;
        self.expires = head
            .expires
            .min(head.issued.saturating_add(trust.max_age_seconds));
        let reply = encoded(
            json!({"sequence":head.sequence,"active":active,"expires":self.expires,
            "signature":verified.snapshot().signature}),
        )?;
        self.catalog = Some(verified);
        Ok(reply)
    }
    fn session(&mut self) -> Result<&mut Session> {
        self.session
            .as_mut()
            .ok_or_else(|| "open a sandbox package first".into())
    }
    fn handle(&mut self, request: &[u8], payload: &[u8], aux: &[u8], now: u64) -> Result<Reply> {
        let command: Command =
            serde_json::from_slice(request).map_err(|e| format!("web sandbox protocol: {e}"))?;
        if !self.configured && !matches!(command, Command::Configure { .. }) {
            return Err("configure a web sandbox first".into());
        }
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
                        return Err("choose one signature worker in a browser".into());
                    }
                }
                self.configured = true;
                self.trust = trust;
                encoded(json!({"format":1,"local":local,"guest_sha256":guest_digest()}))
            }
            Command::Catalog { previous_signature } => {
                self.refresh(payload, aux, previous_signature.as_deref(), now)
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
                self.digest = receipt.map(|r| r.release.sha256);
                self.session = Some(session);
                Ok(reply)
            }
            Command::Propose { entry, arguments } => {
                self.current(now)?;
                let (ticket, outcome) = self.session()?.propose(&entry, &arguments)?;
                encoded(json!({"ticket":ticket,"outcome":outcome}))
            }
            Command::Accept { ticket } => {
                if let Err(error) = self.current(now) {
                    let _ = self.session()?.reject(ticket);
                    return Err(error);
                }
                encoded(self.session()?.accept(ticket)?)
            }
            Command::Reject { ticket } => {
                self.session()?.reject(ticket)?;
                encoded(true)
            }
            Command::Save => serde_json::to_vec(self.session()?.save())
                .map(|mut bytes| {
                    // The native CLI writes one newline after the compact value.
                    bytes.push(10);
                    Reply::Save(bytes)
                })
                .map_err(|e| e.to_string()),
            Command::Status => {
                let s = self.session()?;
                encoded(
                    json!({"version":s.save().version,"pending":s.save().pending.len(),"disabled":s.disabled(),
                    "reviewing":s.reviewing(),"faults":s.faults()}),
                )
            }
            Command::Pending => {
                self.current(now)?;
                encoded(&self.session()?.save().pending)
            }
            Command::Acknowledge { commit, position } => {
                self.current(now)?;
                self.session()?.acknowledge(
                    commit.parse().map_err(|_| "bad commit cursor")?,
                    position.parse().map_err(|_| "bad position cursor")?,
                )?;
                encoded(true)
            }
            Command::Disable => {
                self.session()?.disable();
                encoded(true)
            }
            Command::Recover => {
                self.current(now)?;
                self.session()?.recover()?;
                encoded(true)
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod abi {
    use super::*;
    use std::cell::RefCell;
    const CAP: [usize; 3] = [6 << 20, 16 << 20, 24 << 20];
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
