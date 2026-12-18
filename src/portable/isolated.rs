//! Signed desktop migrations. A destination supplies the schemas, catalog,
//! grants, reviewed package identities and worker budget. Only the decoded
//! old value reaches a migration function. It cannot select code or links.

use super::{
    migration, Admission, Catalog, Document, Migration, Opened, Plan, SignedSelection, Store,
};
use crate::{
    package_registry::{AdmissionWindow, Client, Receipt},
    sandbox::{
        guest_digest,
        process::{Mode, ProcessLimits, Worker, WorkerPool},
        Rights,
    },
};
use ink_core::LangResult;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

pub use crate::sandbox::composition::Member;

/// The public type and the version *before* one upgrade step.
pub type Edge = (String, u32);

/// The host chooses the authenticated principal and the absolute path to its
/// trusted Ink CLI. Share one pool with other actions in this quota window.
pub struct Workers<'a> {
    pub pool: &'a WorkerPool,
    pub principal: u64,
    pub executable: &'a Path,
    pub process_limits: ProcessLimits,
    pub memory_bytes: u64,
}

struct Bound {
    worker: Worker,
    entry: String,
}

/// One immutable schema set and one signed catalog head. Reopen after a
/// refresh. The session holds no registry transport, credentials or keys.
pub struct Session<'a> {
    schemas: &'a Catalog,
    methods: BTreeMap<Edge, Bound>,
    receipts: BTreeMap<Edge, Receipt>,
    authority: AdmissionWindow,
    observed: u64,
}

/// A proposed document, its incoming decisions and the signed bindings in
/// scope. Reject with an error. Do not perform external effects in review.
pub struct Proposal<'a> {
    pub document: &'a Document,
    pub plan: &'a Plan,
    pub bindings: &'a BTreeMap<Edge, Receipt>,
    /// Present only when the incoming data came from a signed pack.
    pub source: Option<&'a SignedSelection>,
}

enum Input<'a> {
    Save,
    Selected(&'a Document),
    Signed(&'a SignedSelection),
}

impl<'a> Workers<'a> {
    pub fn new(pool: &'a WorkerPool, principal: u64, executable: &'a Path) -> Self {
        Self {
            pool,
            principal,
            executable,
            process_limits: ProcessLimits::default(),
            memory_bytes: 512 << 20,
        }
    }

    /// Verify all archives before starting the first process. A binding
    /// grants one pure function. Existing AddFields steps may follow or
    /// precede it. An embedded Ink session cannot substitute for a child.
    pub fn verified<'s>(
        &self,
        client: &Client<'_>,
        schemas: &'s Catalog,
        members: BTreeMap<Edge, Member<'_>>,
    ) -> LangResult<Session<'s>> {
        if members.is_empty() || members.len() > 32 {
            return Err("expected 1..32 signed migration bindings".into());
        }
        let authority = client.window();
        let mut session = Session {
            observed: authority.current()?,
            authority,
            schemas,
            methods: BTreeMap::new(),
            receipts: BTreeMap::new(),
        };
        let mut bytes = 32usize << 20;
        let mut memory = 512u64 << 20;
        for (edge, member) in &members {
            let next = edge.1.checked_add(1).ok_or("version overflow")?;
            if !schemas.definitions.contains_key(edge)
                || schemas.definition(&edge.0, next).is_none()
                || schemas.migrations.contains_key(edge)
            {
                return Err("missing schema or duplicate migration binding".into());
            }
            let policy = &member.policy;
            policy.limits.validate()?;
            if policy.entries.len() != 1
                || !policy.channels.is_empty()
                || policy.entries.values().any(|v| *v != Rights::default())
            {
                return Err("migration requires a single effect-free grant".into());
            }
            if member.archive.len() > bytes.min(policy.limits.archive_bytes as usize) {
                return Err("migration archive budget exceeded".into());
            }
            bytes -= member.archive.len();
            memory = memory
                .checked_sub(u64::from(policy.limits.memory_bytes))
                .ok_or("aggregate migration memory limit exceeded")?;
            let receipt = client.verify_archive(member.archive)?;
            if receipt.release.sha256 != policy.package_sha256 {
                return Err("migration archive differs from host pin".into());
            }
            session.receipts.insert(edge.clone(), receipt);
        }
        for (edge, member) in members {
            session.current()?;
            let mut worker = self.pool.spawn(
                self.principal,
                self.executable,
                Mode::Local,
                self.process_limits,
                self.memory_bytes,
            )?;
            if worker.isolation().is_none() || worker.guest_sha256() != guest_digest() {
                return Err("expected a restricted worker with the same compiler guest".into());
            }
            let entry = member
                .policy
                .entries
                .keys()
                .next()
                .ok_or("missing migration grant")?
                .clone();
            let report = worker.open(member.archive, &member.policy, None)?.report;
            if report.package_sha256 != member.policy.package_sha256
                || !report
                    .entries
                    .get(&entry)
                    .is_some_and(|e| e.kind == "fn" && e.requires == Rights::default())
            {
                return Err("expected a checked pure migration function".into());
            }
            session.methods.insert(edge, Bound { worker, entry });
        }
        session.current()?;
        Ok(session)
    }
}

fn running(cancel: &AtomicBool) -> LangResult<()> {
    if cancel.load(Ordering::Acquire) {
        return Err("migration cancelled".into());
    }
    Ok(())
}

impl Session<'_> {
    fn current(&mut self) -> LangResult<()> {
        let now = self.authority.current()?;
        if now < self.observed {
            return Err("registry clock moved backwards during migration".into());
        }
        self.observed = now;
        Ok(())
    }

    /// Validate the entire incoming closure and the destination's step
    /// budget before passing any record to an Ink function.
    pub fn preflight(&mut self, doc: &Document, policy: &Admission) -> LangResult<Plan> {
        self.current()?;
        self.schemas.plan_with(doc, policy, |edge| {
            match self.schemas.migrations.get(edge) {
                Some(Migration::AddFields) => Ok(()),
                Some(Migration::Ink { .. }) => {
                    Err("embedded migration denied in restricted session".into())
                }
                None => match self.methods.get(edge) {
                    Some(m) if !m.worker.closed() => Ok(()),
                    Some(_) => Err("closed migration worker".into()),
                    None => Err(format!("missing migration {} v{}", edge.0, edge.1)),
                },
            }
        })
    }

    fn prepare(
        &mut self,
        doc: &Document,
        policy: &Admission,
        cancel: &AtomicBool,
        source: Option<&SignedSelection>,
    ) -> LangResult<(Document, Plan)> {
        running(cancel)?;
        if let Some(s) = source {
            s.check()?;
        }
        let plan = self.preflight(doc, policy)?;
        let schemas = self.schemas;
        let next = migration::stage(&schemas.definitions, doc, &plan, |edge, old, new, data| {
            running(cancel)?;
            if matches!(schemas.migrations.get(edge), Some(Migration::AddFields)) {
                return migration::add_fields(old, new, data);
            }
            self.current()?;
            if let Some(s) = source {
                s.check()?;
            }
            let m = self.methods.get_mut(edge).ok_or("lost migration binding")?;
            let reply = m
                .worker
                .propose(&m.entry, &Value::Array(vec![data]))?
                .accept()?;
            if reply.committed || reply.version != 0 || !reply.events.is_empty() {
                m.worker.close();
                return Err("migration produced effects".into());
            }
            Ok(reply.result)
        })?;
        Ok((next, plan))
    }

    /// Upgrade a destination's existing save. The review sees the proposed
    /// revision. A no-op still checks the save token and publisher authority.
    pub fn upgrade(
        &mut self,
        store: &Store,
        policy: &Admission,
        cancel: &AtomicBool,
        review: impl FnOnce(&Proposal<'_>) -> LangResult<()>,
    ) -> LangResult<(Opened, Plan)> {
        self.transact(store, Input::Save, policy, cancel, review)
    }

    /// Transfer a closed selection made with [Document::select]. Authenticate
    /// the incoming data separately. Existing destination records never go to
    /// the worker. A colliding ID rejects the entire transfer before dispatch.
    pub fn import(
        &mut self,
        store: &Store,
        selected: &Document,
        policy: &Admission,
        cancel: &AtomicBool,
        review: impl FnOnce(&Proposal<'_>) -> LangResult<()>,
    ) -> LangResult<(Opened, Plan)> {
        self.transact(store, Input::Selected(selected), policy, cancel, review)
    }

    /// Import a closed selection from an independently pinned data release.
    /// The data and migration publishers can use different registries. Both
    /// signed heads must still be current when the save is published.
    pub fn import_signed(
        &mut self,
        store: &Store,
        selected: &SignedSelection,
        policy: &Admission,
        cancel: &AtomicBool,
        review: impl FnOnce(&Proposal<'_>) -> LangResult<()>,
    ) -> LangResult<(Opened, Plan)> {
        self.transact(store, Input::Signed(selected), policy, cancel, review)
    }

    fn transact(
        &mut self,
        store: &Store,
        input: Input<'_>,
        policy: &Admission,
        cancel: &AtomicBool,
        review: impl FnOnce(&Proposal<'_>) -> LangResult<()>,
    ) -> LangResult<(Opened, Plan)> {
        running(cancel)?;
        let saved = store.open()?;
        let (incoming, source) = match input {
            Input::Save => (None, None),
            Input::Selected(doc) => (Some(doc), None),
            Input::Signed(s) => (Some(s.document()), Some(s)),
        };
        if let Some(doc) = incoming {
            if doc
                .entries
                .keys()
                .any(|k| saved.document.entries.contains_key(k))
            {
                return Err("portable ID collision".into());
            }
        }
        let (mut next, plan) =
            self.prepare(incoming.unwrap_or(&saved.document), policy, cancel, source)?;
        if incoming.is_some() {
            next = saved.document.combine(&next)?;
        }
        let next = saved.propose(next)?;
        running(cancel)?;
        self.current()?;
        if let Some(s) = source {
            s.check()?;
        }
        review(&Proposal {
            document: &next,
            plan: &plan,
            bindings: &self.receipts,
            source,
        })?;
        let accepted = store.commit_guarded(&saved, &next, true, || {
            let guard = self
                .authority
                .lock_checkpoints(source.map(|s| &s.authority))?;
            self.current()?;
            if let Some(s) = source {
                s.check()?;
            }
            running(cancel)?;
            Ok(guard)
        })?;
        Ok((accepted, plan))
    }
}
