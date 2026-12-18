//! Same trust, clock and checkpoint rules for data readers and execution hosts.
use super::{encoded, Reply, Result};
use crate::package_registry::{
    AuthorityRotation, SignedCatalog, Trust, VerifiedCatalog, MAX_CATALOG,
};
use serde_json::json;

#[derive(Default)]
pub(super) struct Registry {
    pub(super) trust: Option<Trust>,
    catalog: Option<VerifiedCatalog>,
    pub(super) expires: u64,
    pub(super) observed: u64,
    pub(super) digests: Vec<String>,
}
impl Registry {
    pub(super) fn current(&self, now: u64) -> Result<Option<&VerifiedCatalog>> {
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
    pub(super) fn refresh(
        &mut self,
        bytes: &[u8],
        previous: &[u8],
        previous_signature: Option<&str>,
        now: u64,
        offline: bool,
    ) -> Result<(Reply, bool)> {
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
        let head = &verified.snapshot().catalog;
        self.expires = head
            .expires
            .min(head.issued.saturating_add(trust.max_age_seconds));
        let reply = encoded(
            json!({"sequence":head.sequence,"active":active,"expires":self.expires,
            "signature":verified.snapshot().signature,"observed":now}),
        )?;
        self.catalog = Some(verified);
        Ok((reply, active))
    }
    pub(super) fn rotate(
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
}
