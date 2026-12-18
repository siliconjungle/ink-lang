//! Planned registry-authority changes. Input is just signed bytes. Publishing,
//! persistence, identity, transport, and the initial pin stay with the host.
use super::*;
const DOMAIN: &[u8] = b"ink.authority-rotation.v1\0";

/// Only one copy of the release history is needed. The predecessor is
/// reconstructed from the successor and its original header and signature.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AuthorityRotation {
    pub format: u32,
    pub previous_authority: String,
    pub previous_issued: u64,
    pub previous_expires: u64,
    pub previous_signature: String,
    pub next: SignedCatalog,
    pub authorization: String,
}

impl AuthorityRotation {
    fn statement(&self) -> LangResult<Vec<u8>> {
        #[derive(Serialize)]
        struct Authorization<'a> {
            format: u32,
            registry: &'a str,
            sequence: u64,
            previous_authority: &'a str,
            previous_signature: &'a str,
            next_authority: &'a str,
            next_signature: &'a str,
        }
        let next = &self.next.catalog;
        message(
            DOMAIN,
            &Authorization {
                format: self.format,
                registry: &next.registry,
                sequence: next.sequence,
                previous_authority: &self.previous_authority,
                previous_signature: &self.previous_signature,
                next_authority: &next.authority,
                next_signature: &self.next.signature,
            },
        )
    }
    /// Both signers must participate. No grant, release, revocation, scope
    /// change, publisher rotation or policy relaxation rides along.
    pub fn issue(
        current: &SignedCatalog,
        old: &dyn Signer,
        successor: &dyn Signer,
        now: u64,
        lifetime: u64,
    ) -> LangResult<Self> {
        let prior = &current.catalog;
        let policy = Trust::new(prior.registry.clone(), old.public_key());
        current.authenticate(&policy)?;
        if now < prior.issued || successor.public_key() == prior.authority {
            return Err("rotation requires a distinct successor and monotonic issue time".into());
        }
        let mut c = prior.clone();
        c.authority = successor.public_key();
        c.sequence = c.sequence.checked_add(1).ok_or("revision exhausted")?;
        c.issued = now;
        c.expires = now.checked_add(lifetime).ok_or("lifetime overflow")?;
        let mut result = Self {
            format: FORMAT,
            previous_authority: prior.authority.clone(),
            previous_issued: prior.issued,
            previous_expires: prior.expires,
            previous_signature: current.signature.clone(),
            next: c.signed(successor)?,
            authorization: String::new(),
        };
        result.authorization = old.sign(&result.statement()?)?;
        result.verify(&policy, now, Some(current), None)?;
        result.to_bytes()?;
        Ok(result)
    }
    pub fn to_bytes(&self) -> LangResult<Vec<u8>> {
        let b = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        if b.len() > MAX_CATALOG {
            return Err("rotation byte limit".into());
        }
        Ok(b)
    }
    pub fn from_bytes(bytes: &[u8]) -> LangResult<Self> {
        decode(bytes, MAX_CATALOG)
    }

    /// Revalidate the predecessor, both authorizations and all local
    /// restrictions. A newer signed head may refresh an expired transition.
    /// Persist the new trust and verified head before permitting any use.
    pub fn verify(
        &self,
        trust: &Trust,
        now: u64,
        previous: Option<&SignedCatalog>,
        latest: Option<&SignedCatalog>,
    ) -> LangResult<(Trust, VerifiedCatalog)> {
        trust.validate()?;
        let next = &self.next.catalog;
        if self.format != FORMAT
            || self.previous_authority != trust.authority
            || next.registry != trust.registry
            || next.authority == trust.authority
            || next.sequence <= trust.min_sequence
            || next.issued < self.previous_issued
            || next.issued > now
            || trust.retired_authorities.contains(&next.authority)
        {
            return Err("invalid rotation scope, predecessor, successor, time or sequence".into());
        }
        let mut policy = trust.clone();
        policy.retired_authorities.push(trust.authority.clone());
        policy.authority = next.authority.clone();
        policy.min_sequence = next.sequence;
        policy.validate()?;
        // Strict signatures authenticate the typed catalogs, including both
        // lifetimes. Authenticate both signatures again under a distinct
        // rotation domain with the locally pinned *old* key.
        check_signature(&trust.authority, &self.statement()?, &self.authorization)?;
        self.next.authenticate(&policy)?;
        let mut prior = self.next.clone();
        prior.catalog.authority = self.previous_authority.clone();
        prior.catalog.issued = self.previous_issued;
        prior.catalog.expires = self.previous_expires;
        prior.catalog.sequence -= 1;
        prior.signature = self.previous_signature.clone();
        prior.authenticate(trust)?;
        let head = latest.unwrap_or(&self.next);
        if let Some(seen) = previous {
            if seen.catalog.authority == trust.authority {
                seen.authenticate(trust)?;
                prior.progresses(seen)?;
            } else {
                // Retry after the new head was written but before the host
                // could persist the replacement policy. Never rewind it.
                seen.authenticate(&policy)?;
                seen.progresses(&self.next)?;
                head.progresses(seen)?;
            }
        }
        let checked = head.clone().verify(&policy, now, Some(&self.next))?;
        Ok((policy, checked))
    }
}
