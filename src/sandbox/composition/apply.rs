use super::*;

/// All candidates are visible to the trusted host before any mutation is
/// published. A ticket is scoped to this live composition.
#[derive(Debug, Serialize)]
pub struct Review<'a> {
    pub ticket: u64,
    pub calls: BTreeMap<&'a str, &'a Outcome>,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Delivery {
    pub committed: bool,
    pub version: u64,
    pub events: Vec<Event>,
    pub usage: Usage,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Receipt {
    pub outputs: BTreeMap<String, Value>,
    pub stages: BTreeMap<String, Delivery>,
}

// Size borrowed values before copying. A single result can feed several
// parameters, so an individual result cap does not bound the assembled array.
struct Allowance(usize);
impl std::io::Write for Allowance {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 = self
            .0
            .checked_sub(bytes.len())
            .ok_or_else(|| std::io::Error::other("argument transfer limit"))?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn arguments(
    stage: &CheckedStage,
    inputs: &BTreeMap<String, Value>,
    pending: &BTreeMap<String, PendingCall>,
    limit: u32,
) -> Result<Value> {
    let refs = stage
        .arguments
        .iter()
        .map(|arg| match arg {
            Source::Input(key) => inputs.get(key).ok_or("missing composition input"),
            Source::From(id) => pending
                .get(id)
                .map(|p| &p.outcome.result)
                .ok_or("missing staged result"),
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    serde_json::to_writer(Allowance(limit as usize), &refs).map_err(|e| e.to_string())?;
    Ok(Value::Array(refs.into_iter().cloned().collect()))
}

impl Composition {
    pub fn reviewing(&self) -> bool {
        self.pending.is_some()
    }

    fn idle(&self) -> Result<()> {
        if self.pending.is_some() {
            return Err("composition is awaiting host review".into());
        }
        Ok(())
    }

    pub fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            format: 1,
            plan_sha256: self.description.plan_sha256.clone(),
            members: self
                .members
                .iter()
                .map(|(k, s)| (k.clone(), s.save().clone()))
                .collect(),
        }
    }

    /// Link independently before importing state. On any mismatch the entire
    /// candidate is dropped. The caller retains its last accepted graph.
    pub fn resume(
        plan: Plan,
        members: BTreeMap<String, Member<'_>>,
        budget: Budget,
        checkpoint: Checkpoint,
    ) -> Result<Self> {
        let mut graph = Self::link(plan, members, budget)?;
        if checkpoint.format != 1
            || checkpoint.plan_sha256 != graph.description.plan_sha256
            || !checkpoint.members.keys().eq(graph.members.keys())
        {
            return Err("checkpoint does not match this composition".into());
        }
        for (id, save) in checkpoint.members {
            let s = graph
                .members
                .get_mut(&id)
                .ok_or("missing checkpoint member")?;
            s.validate_save(&save).map_err(|e| format!("{id}: {e}"))?;
            Session::reload(
                s.machine.as_mut().ok_or("missing admitted instance")?,
                &save,
                &s.policy.limits,
            )
            .map_err(|e| format!("{id}: {e}"))?;
            s.save = save;
        }
        Ok(graph)
    }

    /// Read-only access retains provenance and exposes fault and outbox state.
    pub fn member(&self, id: &str) -> Option<&Session> {
        self.members.get(id)
    }

    pub fn acknowledge(&mut self, id: &str, commit: u64, position: u64) -> Result<()> {
        self.idle()?;
        self.members
            .get_mut(id)
            .ok_or("unknown composition member")?
            .acknowledge(commit, position)
    }

    pub fn disable(&mut self, id: &str) -> Result<()> {
        if !self.members.contains_key(id) {
            return Err("unknown composition member".into());
        }
        if let Some(pending) = self.pending.take() {
            self.discard(pending);
        }
        self.members.get_mut(id).ok_or("missing member")?.disable();
        Ok(())
    }

    pub fn recover(&mut self, id: &str) -> Result<()> {
        self.idle()?;
        self.members
            .get_mut(id)
            .ok_or("unknown composition member")?
            .recover()
    }

    fn discard(&mut self, candidates: BTreeMap<String, PendingCall>) {
        // A peer's failure is not this package's fault. Discard speculative
        // machines without incrementing the other members' disable counters.
        // They will restart from the last accepted save on their next call.
        for id in candidates.keys() {
            if let Some(s) = self.members.get_mut(id) {
                s.machine = None;
            }
        }
    }

    pub fn propose(&mut self, inputs: &BTreeMap<String, Value>) -> Result<Review<'_>> {
        self.idle()?;
        let ticket = self
            .ticket
            .checked_add(1)
            .ok_or("composition ticket exhausted")?;
        if !inputs.keys().eq(self.description.inputs.keys()) {
            return Err("missing or extra composition inputs".into());
        }
        for (id, session) in &self.members {
            if session.disabled() {
                return Err(format!("{id}: sandbox disabled"));
            }
        }
        let mut candidates = BTreeMap::new();
        let attempt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<()> {
            for id in &self.description.order {
                let stage = &self.description.stages[id];
                let member = self.members.get_mut(id).ok_or("missing stage instance")?;
                let args = arguments(
                    stage,
                    inputs,
                    &candidates,
                    member.policy.limits.argument_bytes,
                )
                .map_err(|e| format!("{id}: {e}"))?;
                let candidate = member
                    .stage_call(&stage.entry, &args, |_| Ok(()))
                    .map_err(|e| format!("{id}: {e}"))?;
                let declined = stage.kind == "change" && !candidate.outcome.committed;
                candidates.insert(id.clone(), candidate);
                // A typed Err from a change is a domain rejection, not a trap
                // and not permission to publish an earlier member's writes.
                if declined {
                    return Err(format!("{id}: change rolled back"));
                }
            }
            Ok(())
        }));
        match attempt {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                self.discard(candidates);
                return Err(error);
            }
            Err(payload) => {
                self.discard(candidates);
                std::panic::resume_unwind(payload);
            }
        }
        self.ticket = ticket;
        let calls = self
            .pending
            .insert(candidates)
            .iter()
            .map(|(name, c)| (name.as_str(), &c.outcome))
            .collect();
        Ok(Review { ticket, calls })
    }

    fn take(&mut self, ticket: u64) -> Result<BTreeMap<String, PendingCall>> {
        if ticket != self.ticket {
            return Err("stale composition ticket".into());
        }
        self.pending
            .take()
            .ok_or_else(|| "no pending composition".into())
    }

    pub fn reject(&mut self, ticket: u64) -> Result<()> {
        let candidates = self.take(ticket)?;
        self.discard(candidates);
        Ok(())
    }

    /// There is no fallible guest work or host callback between these
    /// publications. Store the checkpoint atomically before delivering events.
    pub fn accept(&mut self, ticket: u64) -> Result<Receipt> {
        let candidates = self.take(ticket)?;
        if !candidates.keys().eq(self.members.keys()) {
            self.discard(candidates);
            return Err("incomplete composition proposal".into());
        }
        let mut stages = BTreeMap::new();
        let mut outputs = BTreeMap::new();
        // Both collections have the identical private, sorted set of stage IDs.
        for ((id, session), (key, candidate)) in self.members.iter_mut().zip(candidates) {
            debug_assert_eq!(id, &key);
            let Outcome {
                committed,
                events,
                version,
                result,
                usage,
            } = session.publish(candidate);
            if self.description.outputs.contains(id) {
                outputs.insert(id.clone(), result);
            }
            stages.insert(
                key,
                Delivery {
                    committed,
                    version,
                    events,
                    usage,
                },
            );
        }
        Ok(Receipt { outputs, stages })
    }

    pub fn invoke_validated(
        &mut self,
        inputs: &BTreeMap<String, Value>,
        review: impl FnOnce(&Review<'_>) -> Result<()>,
    ) -> Result<Receipt> {
        let candidate = self.propose(inputs)?;
        let ticket = candidate.ticket;
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| review(&candidate))) {
            Ok(Ok(())) => self.accept(ticket),
            Ok(Err(error)) => {
                self.reject(ticket)?;
                Err(error)
            }
            Err(payload) => {
                let _ = self.reject(ticket);
                std::panic::resume_unwind(payload)
            }
        }
    }
}
