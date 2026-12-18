//! A prepared field reuses admitted, pure generators across commands.
//! Only the host retains checkpoints. Each command starts from an explicitly
//! authenticated checkpoint or from a new, empty field.
use super::*;
use crate::generation::{plan, Layer};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Binding {
    layer: Layer,
    bytes: usize,
    policy: Policy,
}

impl Host {
    pub(super) fn open_field(
        &mut self,
        now: u64,
        plan: plan::Plan,
        bindings: Vec<Binding>,
        mut payload: &[u8],
    ) -> Result<Reply> {
        if !(1..=4).contains(&bindings.len()) || payload.len() > 16 << 20 {
            return Err("expected one to four web field bindings within the archive limit".into());
        }
        let mut memory = 128u64 << 20;
        let mut packages = BTreeMap::new();
        let mut receipts = BTreeMap::new();
        for Binding {
            layer,
            bytes,
            policy,
        } in bindings
        {
            let (archive, rest) = payload
                .split_at_checked(bytes)
                .ok_or("incomplete generator archive")?;
            payload = rest;
            if let Some(r) = self.check_input(now, archive, &policy.limits)? {
                receipts.insert(layer.to_string(), r);
            }
            memory = memory
                .checked_sub(u64::from(policy.limits.memory_bytes))
                .ok_or("aggregate generator memory exceeds the worker profile")?;
            if packages.insert(layer, (archive, policy)).is_some() {
                return Err("duplicate generator layer".into());
            }
        }
        if !payload.is_empty() {
            return Err("trailing generator archive data".into());
        }
        let provenance = self.registry.trust.as_ref().map(|_| receipts);
        let field = plan.prepare(
            packages.keys().copied(),
            1,
            false,
            provenance.clone(),
            |algorithms, layer, entry| {
                let (archive, policy) = packages.get(&layer).ok_or("missing generator binding")?;
                algorithms.package(layer, archive, policy.clone(), entry, 1)
            },
        )?;
        let reply = encoded(json!({"layers":packages.keys().collect::<Vec<_>>(),
            "guest_sha256":guest_digest(),"provenance":provenance}))?;
        self.registry.digests = provenance
            .into_iter()
            .flat_map(|map| map.into_values())
            .map(|r| r.release.sha256)
            .collect();
        self.field = Some(field);
        Ok(reply)
    }

    pub(super) fn generate(
        &self,
        now: u64,
        plan: plan::Plan,
        budget: usize,
        sha256: Option<String>,
        checkpoint: &[u8],
    ) -> Result<Reply> {
        self.registry.current(now)?;
        let field = self.field.as_ref().ok_or("open a field first")?;
        if !(1..=256).contains(&budget) {
            return Err("expected a web generation budget of 1..256 cells".into());
        }
        let resume = match (checkpoint.is_empty(), sha256.as_deref()) {
            (true, None) => None,
            (false, Some(hash)) => Some((checkpoint, hash)),
            _ => return Err("supply both a generation checkpoint and its trusted digest".into()),
        };
        let result = field.generate(plan, budget, resume, true)?;
        let mut bytes = result.receipt;
        let save = result.checkpoint.ok_or("missing generation checkpoint")?;
        if bytes.len() + save.len() > CAP[2] {
            return Err("web generation reply exceeds limit, request a smaller window".into());
        }
        // A compact, one-line receipt followed by the exact native file.
        bytes.extend_from_slice(&save);
        Ok(Reply::Save(bytes))
    }
}
