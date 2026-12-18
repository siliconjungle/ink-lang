//! A worker hosts a single trust domain and one live plan. Receipts pin
//! *each* release independently, including two stages using the same archive.
use super::*;
use composition::Member;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PublicFile {
    id: Option<String>,
    bytes: usize,
}

/// Byte framing preserves all integer fields and duplicate-key diagnostics.
/// An advisory preview never updates the active session, grants or catalog.
pub(super) fn preview(plan: Plan, files: Vec<PublicFile>, mut payload: &[u8]) -> Result<Reply> {
    if files.len() > 160 || payload.len() > 8 << 20 {
        return Err("worker interface preview limit".into());
    }
    let (mut bindings, mut deps) = (BTreeMap::new(), Vec::new());
    for file in files {
        let (bytes, rest) = payload
            .split_at_checked(file.bytes)
            .ok_or("truncated interface data")?;
        payload = rest;
        let api = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if let Some(id) = file.id {
            if bindings.insert(id, api).is_some() {
                return Err("duplicate interface binding".into());
            }
        } else {
            deps.push(api);
        }
    }
    if !payload.is_empty() {
        return Err("trailing interface data".into());
    }
    encoded(plan.preflight(&bindings, &deps)?)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Binding {
    id: String,
    bytes: usize,
    policy: Policy,
}

impl Host {
    pub(super) fn composition(&mut self) -> Result<&mut Composition> {
        self.graph
            .as_mut()
            .ok_or_else(|| "link a composition first".into())
    }
    pub(super) fn reject(&mut self, ticket: u64) -> Result<()> {
        match &mut self.graph {
            Some(g) => g.reject(ticket),
            None => self.session()?.reject(ticket),
        }
    }
    pub(super) fn member(&self, id: Option<&str>) -> Result<&Session> {
        match id {
            Some(id) => self
                .graph
                .as_ref()
                .and_then(|g| g.member(id))
                .ok_or_else(|| "unknown composition member".into()),
            None => self
                .session
                .as_ref()
                .ok_or_else(|| "select a composition member or open a package".into()),
        }
    }
    pub(super) fn compose(
        &mut self,
        now: u64,
        plan: Plan,
        bindings: Vec<Binding>,
        mut budget: Budget,
        mut payload: &[u8],
        save: &[u8],
    ) -> Result<Reply> {
        // The outer worker has finite memory in addition to each guest's
        // private Wasmi ceiling. Leave room for the compact JSON save, the
        // payload slots and simultaneous host review of all member events.
        budget.stages = budget.stages.min(4);
        budget.archive_bytes = budget.archive_bytes.min(16 << 20);
        budget.memory_bytes = budget.memory_bytes.min(128 << 20);
        budget.transfer_bytes = budget.transfer_bytes.min(16 << 20);
        if bindings.is_empty()
            || bindings.len() > budget.stages as usize
            || plan.stages.len() != bindings.len()
        {
            return Err("invalid number of worker composition bindings".into());
        }
        let mut members = BTreeMap::new();
        let mut receipts = BTreeMap::new();
        let mut state = 0u64;
        let mut pending = 0u64;
        for Binding { id, bytes, policy } in bindings {
            let (archive, rest) = payload
                .split_at_checked(bytes)
                .ok_or("incomplete member archive")?;
            payload = rest;
            let provenance = self
                .check_input(now, archive, &policy.limits)
                .map_err(|e| format!("{id}: {e}"))?;
            state += u64::from(policy.limits.state_bytes);
            pending += u64::from(policy.limits.pending_bytes);
            if state > 4 << 20 || pending > 4 << 20 {
                return Err("aggregate save exceeds the worker profile".into());
            }
            if let Some(r) = provenance {
                receipts.insert(id.clone(), r);
            }
            if members.insert(id, Member { archive, policy }).is_some() {
                return Err("duplicate composition member".into());
            }
        }
        if !payload.is_empty() {
            return Err("trailing composition archive data".into());
        }
        let graph = if save.is_empty() {
            Composition::link(plan, members, budget)?
        } else {
            let checkpoint =
                serde_json::from_slice(save).map_err(|_| "invalid composition save")?;
            Composition::resume(plan, members, budget, checkpoint)?
        };
        let provenance = self.registry.trust.as_ref().map(|_| &receipts);
        let reply = encoded(json!({"description":graph.description(),"provenance":provenance}))?;
        self.registry.digests = receipts.into_values().map(|r| r.release.sha256).collect();
        self.graph = Some(graph);
        Ok(reply)
    }
}
