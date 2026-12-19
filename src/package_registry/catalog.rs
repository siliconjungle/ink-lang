use super::*;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    pub package: String,
    pub publisher: String,
}
impl Grant {
    fn validated_key(&self) -> LangResult<VerifyingKey> {
        if !packages::valid_name(&self.package) {
            return Err("expected an exact package name".into());
        }
        key(&self.publisher)
    }
    fn for_release(r: &Release) -> Self {
        Self {
            package: r.package.name.clone(),
            publisher: r.publisher.clone(),
        }
    }
}

/// Supplied locally. Never obtain this from the catalog being verified.
/// Empty allow lists accept the exact grants in the signed catalog. A nonempty
/// allow list further restricts every package, including the dependency closure.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Trust {
    pub format: u32,
    pub registry: String,
    pub authority: String,
    /// Oldest first. Keep the original local checkpoint scope after a
    /// verified authority change. Never source this from a catalog.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retired_authorities: Vec<String>,
    pub min_sequence: u64,
    pub max_age_seconds: u64,
    /// Optional stricter bound on reuse without a supplied signed head.
    /// Zero requires fresh delivery. It can never extend signed lifetimes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_offline_age_seconds: Option<u64>,
    pub max_archive_bytes: u32,
    /// Local scheduling choice, independent of the signed payload.
    #[serde(default = "single_worker")]
    pub signature_workers: u8,
    #[serde(default)]
    pub allow: Vec<Grant>,
    #[serde(default)]
    pub blocked_publishers: Vec<String>,
    #[serde(default)]
    pub blocked_archives: Vec<String>,
}
fn single_worker() -> u8 {
    1
}
fn registry_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 160
        && s.bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\\'))
}
impl Trust {
    pub fn new(registry: String, authority: String) -> Self {
        Self {
            format: FORMAT,
            registry,
            authority,
            retired_authorities: vec![],
            min_sequence: 1,
            max_age_seconds: 86400,
            max_offline_age_seconds: None,
            max_archive_bytes: 8 << 20,
            signature_workers: 1,
            allow: vec![],
            blocked_publishers: vec![],
            blocked_archives: vec![],
        }
    }
    pub fn offline(&self) -> LangResult<Self> {
        self.validate()?;
        let mut offline = self.clone();
        if let Some(age) = self.max_offline_age_seconds {
            if age == 0 {
                return Err("offline reuse disabled by trust policy".into());
            }
            offline.max_age_seconds = age.min(self.max_age_seconds);
        }
        Ok(offline)
    }
    pub fn validate(&self) -> LangResult<()> {
        if self.format != FORMAT
            || !registry_id(&self.registry)
            || self.min_sequence == 0
            || self.min_sequence > MAX_SERIAL
            || self.max_age_seconds == 0
            || self.max_age_seconds > MAX_SERIAL
            || self.max_offline_age_seconds.is_some_and(|n| n > MAX_SERIAL)
            || self.retired_authorities.len() > 128
            || !(1..=16).contains(&self.signature_workers)
            || self.max_archive_bytes == 0
            || self.max_archive_bytes as usize > MAX_ARCHIVE
            || self.allow.len() + self.blocked_publishers.len() + self.blocked_archives.len() > 8192
        {
            return Err("invalid registry trust limits".into());
        }
        key(&self.authority)?;
        let mut seen = BTreeSet::from([&self.authority]);
        for past in &self.retired_authorities {
            key(past)?;
            if !seen.insert(past) {
                return Err("authority key reuse".into());
            }
        }
        for grant in &self.allow {
            grant.validated_key()?;
        }
        for id in &self.blocked_publishers {
            key(id)?;
        }
        for hash in &self.blocked_archives {
            parse_hex::<32>(hash)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    pub format: u32,
    pub registry: String,
    pub authority: String,
    pub sequence: u64,
    pub issued: u64,
    pub expires: u64,
    pub grants: Vec<Grant>,
    pub releases: Vec<Attestation>,
    pub revoked_publishers: Vec<String>,
    pub revoked_archives: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SignedCatalog {
    pub catalog: Catalog,
    pub signature: String,
}
#[derive(Debug, Clone)]
pub enum Change {
    Grant(Grant),
    Publish(Attestation),
    RevokePublisher(String),
    RevokeArchive(String),
    Renew,
}

impl Catalog {
    pub fn signing_bytes(&self) -> LangResult<Vec<u8>> {
        message(CATALOG_DOMAIN, self)
    }
    fn validate(&self, workers: u8) -> LangResult<()> {
        if self.format != FORMAT
            || !registry_id(&self.registry)
            || self.sequence == 0
            || self.sequence > MAX_SERIAL
            || self.expires > MAX_SERIAL
            || self.expires <= self.issued
            || self.grants.len() > 8192
            || self.releases.len() > 8192
            || self.revoked_archives.len() > 8192
            || self.revoked_publishers.len() > 8192
        {
            return Err("invalid catalog format, sequence, lifetime or size".into());
        }
        let mut grants = BTreeMap::new();
        let mut keys = BTreeSet::new();
        let mut packages = BTreeMap::new();
        let mut formats = BTreeMap::new();
        let mut archives = BTreeSet::new();
        for grant in &self.grants {
            let public = grant.validated_key()?;
            if grants
                .insert((&grant.package, &grant.publisher), public)
                .is_some()
            {
                return Err("duplicate publisher grant".into());
            }
            keys.insert(&grant.publisher);
        }
        for a in &self.releases {
            let r = &a.release;
            if !grants.contains_key(&(&r.package.name, &r.publisher)) {
                return Err(format!(
                    "publisher is not authorized for {}",
                    r.package.name
                ));
            }
            if formats
                .insert(&r.package.name, r.format)
                .is_some_and(|kind| kind != r.format)
            {
                return Err("cannot change the release kind of a package".into());
            }
            for dep in &r.dependencies {
                if formats.get(&dep.name) != Some(&FORMAT)
                    || packages.get(&(&dep.name, &dep.version)) != Some(&dep)
                {
                    return Err(format!(
                        "missing or different published dependency {} {}",
                        dep.name, dep.version
                    ));
                }
            }
            if packages
                .insert((&r.package.name, &r.package.version), &r.package)
                .is_some()
                || !archives.insert(&r.sha256)
            {
                return Err("immutable release already exists".into());
            }
        }
        for revoked in &self.revoked_publishers {
            if !keys.remove(revoked) {
                return Err("unknown or already revoked publisher".into());
            }
        }
        for revoked in &self.revoked_archives {
            if !archives.remove(revoked) {
                return Err("unknown or already revoked archive".into());
            }
        }
        if !(1..=16).contains(&workers) {
            return Err("expected 1 to 16 signature workers".into());
        }
        let check =
            |entries: &[Attestation]| entries.iter().try_for_each(Attestation::authenticate);
        if workers == 1 || self.releases.len() < 2 {
            return check(&self.releases);
        }
        #[cfg(target_arch = "wasm32")]
        return Err("the portable Wasm verifier requires one signature worker".into());
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::scope(|scope| {
            let width = self.releases.len().div_ceil(workers as usize);
            let mut handles = vec![];
            for chunk in self.releases.chunks(width) {
                handles.push(
                    std::thread::Builder::new()
                        .spawn_scoped(scope, move || check(chunk))
                        .map_err(|e| format!("signature worker: {e}"))?,
                );
            }
            // All checks are independent, and diagnostics preserve input order.
            handles
                .into_iter()
                .map(|job| {
                    job.join()
                        .unwrap_or_else(|_| Err("signature worker failed".into()))
                })
                .fold(Ok(()), |first, next| first.and(next))
        })
    }
    fn checked_message(&self) -> LangResult<Vec<u8>> {
        self.validate(1)?;
        let bytes = self.signing_bytes()?;
        if bytes.len() + 256 > MAX_CATALOG {
            return Err("catalog byte limit".into());
        }
        Ok(bytes)
    }
    pub(super) fn signed(self, signer: &dyn Signer) -> LangResult<SignedCatalog> {
        let bytes = self.checked_message()?;
        let signature = signer.sign(&bytes)?;
        check_signature(&self.authority, &bytes, &signature)?;
        Ok(SignedCatalog {
            catalog: self,
            signature,
        })
    }
}
impl SignedCatalog {
    pub fn create(
        registry: String,
        authority: &dyn Signer,
        now: u64,
        lifetime: u64,
    ) -> LangResult<Self> {
        Catalog {
            format: FORMAT,
            registry,
            authority: authority.public_key(),
            sequence: 1,
            issued: now,
            expires: now.checked_add(lifetime).ok_or("lifetime overflow")?,
            grants: vec![],
            releases: vec![],
            revoked_publishers: vec![],
            revoked_archives: vec![],
        }
        .signed(authority)
    }
    pub fn to_bytes(&self) -> LangResult<Vec<u8>> {
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        if bytes.len() > MAX_CATALOG {
            return Err("catalog byte limit".into());
        }
        Ok(bytes)
    }
    pub fn from_bytes(bytes: &[u8]) -> LangResult<Self> {
        decode(bytes, MAX_CATALOG)
    }
    pub(super) fn authenticate(&self, policy: &Trust) -> LangResult<()> {
        if self.catalog.registry != policy.registry || self.catalog.authority != policy.authority {
            return Err("catalog does not match the pinned scope and authority".into());
        }
        let bytes = self.catalog.signing_bytes()?;
        if bytes.len() > MAX_CATALOG {
            return Err("catalog byte limit".into());
        }
        check_signature(&policy.authority, &bytes, &self.signature)?;
        self.catalog.validate(policy.signature_workers)
    }
    /// Prior catalogs may be expired, but must still authenticate. Only an
    /// explicit operator action can renew an expired catalog.
    pub fn change(
        &self,
        authority: &dyn Signer,
        now: u64,
        lifetime: u64,
        change: Change,
    ) -> LangResult<Self> {
        self.proposed(authority.public_key(), now, lifetime, change)?
            .signed(authority)
    }
    /// Review a submission using a pinned public authority. Does not require
    /// a signing device, create a new signed head, or grant client admission.
    pub fn review_publication(
        &self,
        authority: &str,
        now: u64,
        lifetime: u64,
        proof: &Attestation,
        archive: &[u8],
    ) -> LangResult<()> {
        proof.check_bytes(archive)?;
        self.proposed(
            authority.to_owned(),
            now,
            lifetime,
            Change::Publish(proof.clone()),
        )?
        .checked_message()?;
        Ok(())
    }
    fn proposed(
        &self,
        authority: String,
        now: u64,
        lifetime: u64,
        change: Change,
    ) -> LangResult<Catalog> {
        let trust = Trust::new(self.catalog.registry.clone(), authority);
        self.authenticate(&trust)?;
        let mut next = self.catalog.clone();
        if now < next.issued {
            return Err("operator clock moved backwards".into());
        }
        next.sequence = next.sequence.checked_add(1).ok_or("revision exhausted")?;
        next.issued = now;
        next.expires = now.checked_add(lifetime).ok_or("lifetime overflow")?;
        match change {
            Change::Grant(g) => {
                if next.revoked_publishers.contains(&g.publisher) {
                    return Err("publisher is revoked".into());
                }
                next.grants.push(g);
            }
            Change::Publish(a) => {
                let publisher = &a.release.publisher;
                if next.revoked_publishers.contains(publisher) {
                    return Err("publisher is revoked".into());
                }
                // Check all previously attested dependencies. Operator limits
                // are separate from each recipient's stricter local policy.
                let mut policy = trust;
                policy.max_archive_bytes = MAX_ARCHIVE as u32;
                let current = VerifiedCatalog::admit(self.clone(), &policy);
                for dep in &a.release.dependencies {
                    if current.by_unit(dep).is_err() {
                        return Err(format!(
                            "missing, revoked or different dependency {}",
                            dep.name
                        ));
                    }
                }
                next.releases.push(a);
            }
            Change::RevokePublisher(id) => next.revoked_publishers.push(id),
            Change::RevokeArchive(hash) => next.revoked_archives.push(hash),
            Change::Renew => {}
        }
        Ok(next)
    }
    pub(crate) fn progresses(&self, prior: &SignedCatalog) -> LangResult<()> {
        let a = &prior.catalog;
        let b = &self.catalog;
        if b.sequence < a.sequence || b.issued < a.issued {
            return Err("catalog rollback".into());
        }
        if b.sequence == a.sequence && self != prior {
            return Err("conflicting catalog at the same sequence".into());
        }
        if !b.grants.starts_with(&a.grants)
            || !b.releases.starts_with(&a.releases)
            || !b.revoked_publishers.starts_with(&a.revoked_publishers)
            || !b.revoked_archives.starts_with(&a.revoked_archives)
        {
            return Err("catalog rewrites previously observed history".into());
        }
        Ok(())
    }
    /// No source, time service or trust file is implicit. A host persisting the
    /// returned catalog must do so before allowing a release to run.
    pub fn verify(
        self,
        trust: &Trust,
        now: u64,
        previous: Option<&SignedCatalog>,
    ) -> LangResult<VerifiedCatalog> {
        trust.validate()?;
        self.authenticate(trust)?;
        if self.catalog.sequence < trust.min_sequence {
            return Err("catalog below minimum trusted sequence".into());
        }
        if let Some(old) = previous {
            if old != &self {
                old.authenticate(trust)?;
                self.progresses(old)?;
            }
        }
        if now < self.catalog.issued {
            return Err("catalog has a future issue time".into());
        }
        if now >= self.catalog.expires || now - self.catalog.issued >= trust.max_age_seconds {
            return Err("expired or locally stale catalog".into());
        }
        Ok(VerifiedCatalog::admit(self, trust))
    }
}

/// A point-in-time decision. Recheck at each admission boundary and after
/// changing sources, local policy or the system clock.
pub struct VerifiedCatalog {
    signed: SignedCatalog,
    positions: BTreeMap<(String, Version), usize>,
    digests: BTreeMap<String, usize>,
    denied: BTreeMap<usize, String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub registry: String,
    pub sequence: u64,
    pub authority: String,
    pub release: Release,
}
impl VerifiedCatalog {
    pub(super) fn admit(signed: SignedCatalog, policy: &Trust) -> Self {
        let c = &signed.catalog;
        let keys: BTreeSet<_> = c
            .revoked_publishers
            .iter()
            .chain(&policy.blocked_publishers)
            .collect();
        let hashes: BTreeSet<_> = c
            .revoked_archives
            .iter()
            .chain(&policy.blocked_archives)
            .collect();
        let allow: BTreeSet<_> = policy.allow.iter().collect();
        let mut positions = BTreeMap::new();
        let mut denied = BTreeMap::new();
        let mut digests = BTreeMap::new();
        for (idx, attestation) in c.releases.iter().enumerate() {
            let r = &attestation.release;
            let reason = if keys.contains(&r.publisher) {
                Some("blocked or revoked publisher".into())
            } else if hashes.contains(&r.sha256) {
                Some("blocked or revoked archive".into())
            } else if !allow.is_empty() && !allow.contains(&Grant::for_release(r)) {
                Some("publisher not allowed by local policy".into())
            } else if r.bytes > policy.max_archive_bytes {
                Some("archive exceeds local byte limit".into())
            } else {
                r.dependencies
                    .iter()
                    .find(|d| {
                        positions
                            .get(&(d.name.clone(), d.version.clone()))
                            .is_none_or(|i| denied.contains_key(i))
                    })
                    .map(|d| format!("unavailable or revoked dependency {}", d.name))
            };
            if let Some(error) = reason {
                denied.insert(idx, error);
            }
            positions.insert((r.package.name.clone(), r.package.version.clone()), idx);
            digests.insert(r.sha256.clone(), idx);
        }
        Self {
            signed,
            positions,
            denied,
            digests,
        }
    }
    pub fn snapshot(&self) -> &SignedCatalog {
        &self.signed
    }
    fn admitted(&self, i: usize) -> LangResult<&Attestation> {
        if let Some(error) = self.denied.get(&i) {
            return Err(error.clone());
        }
        Ok(&self.signed.catalog.releases[i])
    }
    fn by_unit(&self, b: &Binding) -> LangResult<&Attestation> {
        let i = self
            .positions
            .get(&(b.name.clone(), b.version.clone()))
            .ok_or("unpublished dependency")?;
        let result = self.admitted(*i)?;
        if &result.release.package != b {
            return Err("dependency hash mismatch".into());
        }
        Ok(result)
    }
    pub fn entries(&self) -> impl Iterator<Item = &Attestation> {
        self.positions
            .values()
            .filter_map(|&i| self.admitted(i).ok())
    }
    pub fn select(&self, name: &str, req: &VersionReq) -> LangResult<&Attestation> {
        let mut error = "no matching signed release".to_string();
        for ((id, version), i) in self.positions.iter().rev() {
            if id == name && req.matches(version) {
                match self.admitted(*i) {
                    Ok(a) => return Ok(a),
                    Err(reason) => error = reason,
                }
            }
        }
        Err(error)
    }
    pub fn pinned(&self, digest: &str) -> LangResult<&Attestation> {
        parse_hex::<32>(digest)?;
        let i = self
            .digests
            .get(digest)
            .ok_or("archive digest is absent from the signed catalog")?;
        self.admitted(*i)
    }
    /// Recover the current provenance of an admitted digest after a refresh.
    /// Bind the bytes before use. This receipt covers metadata only.
    pub fn pinned_receipt(&self, digest: &str) -> LangResult<Receipt> {
        Ok(self.receipt(self.pinned(digest)?))
    }
    /// Source-only gate used by the compiler, vendor and sandbox paths.
    pub fn verify_archive(&self, bytes: &[u8]) -> LangResult<Receipt> {
        if bytes.starts_with(data::MAGIC) {
            return Err("expected a source archive, found a data pack".into());
        }
        self.verify_object(bytes)
    }
    /// Check transport provenance only. Use data::Profile::open before consuming data.
    pub fn verify_object(&self, bytes: &[u8]) -> LangResult<Receipt> {
        self.verify_content(bytes, None)
    }
    /// Verify both the registry's signed bytes and the host's independent
    /// canonical package pin. The receipt always identifies the original file.
    pub fn verify_package(&self, bytes: &[u8], package_sha256: &str) -> LangResult<Receipt> {
        self.verify_content(bytes, Some(package_sha256))
    }
    fn verify_content(&self, bytes: &[u8], package_pin: Option<&str>) -> LangResult<Receipt> {
        if bytes.is_empty() || bytes.len() > MAX_ARCHIVE {
            return Err("invalid archive size".into());
        }
        let attestation = self.pinned(&fingerprint(bytes))?;
        attestation.check_content(bytes, package_pin)?;
        Ok(self.receipt(attestation))
    }
    pub(super) fn receipt(&self, attestation: &Attestation) -> Receipt {
        let c = &self.signed.catalog;
        Receipt {
            registry: c.registry.clone(),
            authority: c.authority.clone(),
            sequence: c.sequence,
            release: attestation.release.clone(),
        }
    }
}
