//! The directory transport is also the interchange format. Only catalog.json
//! and the explicitly signed content objects are public, never the operator's
//! working tree, seed, credentials, or the recipient's trust configuration.
use super::*;
use ed25519_dalek::{Signer as _, SigningKey};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

pub trait Source {
    fn catalog(&self) -> LangResult<Option<Vec<u8>>>;
    fn archive(&self, sha256: &str, limit: usize) -> LangResult<Option<Vec<u8>>>;
}

/// Implementations must reject conflicting content and enforce compare-and-swap
/// when updating the catalog. A static read-only mirror only implements Source.
pub trait Target: Source {
    fn put_archive(&self, sha256: &str, bytes: &[u8]) -> LangResult<()>;
    fn put_catalog(&self, previous: Option<&[u8]>, bytes: &[u8]) -> LangResult<()>;
}

fn random<const N: usize>() -> LangResult<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|_| "operating system randomness unavailable")?;
    Ok(bytes)
}
fn failure(e: std::io::Error) -> String {
    e.to_string()
}
fn directory(dir: &Path) -> LangResult<()> {
    if dir.symlink_metadata().is_ok_and(|m| m.file_type().is_dir()) {
        Ok(())
    } else {
        Err(format!(
            "expected registry directory without symlinks: {}",
            dir.display()
        ))
    }
}
fn regular(path: &Path) -> LangResult<bool> {
    match path.symlink_metadata() {
        Ok(m) if m.file_type().is_file() => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Ok(_) => Err("registry paths must be regular files without symlinks".into()),
        Err(e) => Err(failure(e)),
    }
}
fn read_optional(path: &Path, limit: usize) -> LangResult<Option<Vec<u8>>> {
    if !regular(path)? {
        return Ok(None);
    }
    let file = File::open(path).map_err(failure)?;
    if !file.metadata().map_err(failure)?.is_file() {
        return Err("expected regular file".into());
    }
    let mut bytes = vec![];
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(failure)?;
    if bytes.len() > limit {
        return Err("registry file exceeds byte limit".into());
    }
    Ok(Some(bytes))
}
pub(super) fn read(path: &Path, limit: usize) -> LangResult<Vec<u8>> {
    read_optional(path, limit)?.ok_or_else(|| format!("missing registry input {}", path.display()))
}
fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}
fn sync_parent(path: &Path) -> LangResult<()> {
    #[cfg(unix)]
    File::open(parent(path))
        .and_then(|x| x.sync_all())
        .map_err(failure)?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}
fn fresh(path: &Path) -> LangResult<File> {
    let mut open = OpenOptions::new();
    open.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open.mode(0o600);
    }
    open.open(path).map_err(failure)
}
/// Same-directory staging. Immutable outputs use an atomic non-replacing link.
pub(super) fn write(path: &Path, bytes: &[u8], replace: bool) -> LangResult<()> {
    let dir = parent(path);
    directory(dir)?;
    if regular(path)? && !replace {
        return Err(format!(
            "registry output already exists: {}",
            path.display()
        ));
    }
    let stage = dir.join(format!(".ink-{}.tmp", hex(&random::<16>()?)));
    let mut file = fresh(&stage)?;
    let result = (|| {
        file.write_all(bytes)
            .and_then(|_| file.sync_all())
            .map_err(failure)?;
        drop(file);
        if replace {
            fs::rename(&stage, path).map_err(failure)?
        } else {
            fs::hard_link(&stage, path).map_err(failure)?;
        }
        sync_parent(path)
    })();
    let _ = fs::remove_file(stage);
    result
}
fn lock(dir: &Path) -> LangResult<File> {
    let path = dir.join(".ink-writer.lock");
    regular(&path)?;
    let f = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
        .map_err(failure)?;
    f.try_lock().map_err(|_| "registry busy, retry operation")?;
    Ok(f)
}
const HEADER: &[u8] = b"ink-ed25519-seed-v1\0";
pub struct KeyFile(SigningKey);
impl KeyFile {
    pub fn generate(path: &Path) -> LangResult<Self> {
        // Never use a destination inside an existing public registry.
        for ancestor in fs::canonicalize(parent(path)).map_err(failure)?.ancestors() {
            if ancestor.join("catalog.json").is_file() && ancestor.join("objects").is_dir() {
                return Err("keep publisher keys outside a registry directory".into());
            }
        }
        let mut seed = Zeroizing::new([0u8; 32]);
        getrandom::fill(seed.as_mut()).map_err(|_| "operating system randomness unavailable")?;
        let mut out = fresh(path)?;
        out.write_all(HEADER)
            .and_then(|_| out.write_all(seed.as_ref()))
            .and_then(|_| out.sync_all())
            .map_err(failure)?;
        sync_parent(path)?;
        Ok(Self(SigningKey::from_bytes(&seed)))
    }
    pub fn open(path: &Path) -> LangResult<Self> {
        if !regular(path)? {
            return Err("missing local signing key".into());
        }
        let mut f = File::open(path).map_err(|_| "unable to open local signing key")?;
        let m = f.metadata().map_err(failure)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if m.permissions().mode() & 0o077 != 0 {
                return Err("signing key must be private to its owner".into());
            }
        }
        let mut header = [0; HEADER.len()];
        if !m.is_file()
            || m.len() != HEADER.len() as u64 + 32
            || f.read_exact(&mut header).is_err()
            || header != HEADER
        {
            return Err("invalid signing key file".into());
        }
        let mut seed = Zeroizing::new([0; 32]);
        f.read_exact(seed.as_mut())
            .map_err(|_| "invalid local signing key")?;
        Ok(Self(SigningKey::from_bytes(&seed)))
    }
}
impl Signer for KeyFile {
    fn public_key(&self) -> String {
        hex(&self.0.verifying_key().to_bytes())
    }
    fn sign(&self, message: &[u8]) -> LangResult<String> {
        Ok(hex(&self.0.sign(message).to_bytes()))
    }
}

#[derive(Debug, Clone)]
pub struct Directory(PathBuf);
impl Directory {
    /// Open an existing static registry, without requiring any write access.
    pub fn open(root: &Path) -> LangResult<Self> {
        directory(root)?;
        Ok(Self(root.to_owned()))
    }
    pub fn create(root: &Path) -> LangResult<Self> {
        fs::create_dir_all(root).map_err(failure)?;
        let dir = Self::open(root)?;
        let objects = root.join("objects");
        fs::create_dir_all(&objects).map_err(failure)?;
        directory(&objects)?;
        Ok(dir)
    }
    fn path(&self, id: &str) -> LangResult<PathBuf> {
        parse_hex::<32>(id)?;
        let dir = self.0.join("objects");
        directory(&dir)?;
        Ok(dir.join(format!("{id}.inkpkg")))
    }
    pub fn initialize(
        root: &Path,
        id: String,
        operator: &dyn Signer,
        now: u64,
        ttl: u64,
    ) -> LangResult<Trust> {
        let catalog = SignedCatalog::create(id.clone(), operator, now, ttl)?;
        fs::create_dir(root).map_err(failure)?;
        let dir = Self::create(root)?;
        dir.put_catalog(None, &catalog.to_bytes()?)?;
        let mut trust = Trust::new(id, operator.public_key());
        trust.max_age_seconds = ttl;
        Ok(trust)
    }
    /// Host-only publication. Verify the publisher before creating the content
    /// object and publish the signed revision last. No compilation here.
    pub fn update(
        &self,
        operator: &dyn Signer,
        now: u64,
        ttl: Option<u64>,
        change: Change,
        archive: Option<&[u8]>,
    ) -> LangResult<SignedCatalog> {
        self.update_if(operator, now, ttl, change, archive, None)
    }
    /// Bind an operator decision to the exact bytes reviewed. put_catalog
    /// also checks the previous head atomically when committing the update.
    pub fn update_if(
        &self,
        operator: &dyn Signer,
        now: u64,
        ttl: Option<u64>,
        change: Change,
        archive: Option<&[u8]>,
        expected_head: Option<&str>,
    ) -> LangResult<SignedCatalog> {
        let head = self.catalog()?.ok_or("missing signed catalog")?;
        if expected_head.is_some_and(|pin| fingerprint(&head) != pin) {
            return Err("catalog changed since review".into());
        }
        let prior = SignedCatalog::from_bytes(&head)?;
        let lifetime = ttl.unwrap_or(prior.catalog.expires.saturating_sub(prior.catalog.issued));
        let object = match (&change, archive) {
            (Change::Publish(a), Some(bytes)) => {
                a.check_bytes(bytes)?;
                Some((a.release.sha256.clone(), bytes))
            }
            (Change::Publish(_), None) | (_, Some(_)) => {
                return Err("publish requires matching archive bytes".into())
            }
            _ => None,
        };
        let next = prior.change(operator, now, lifetime, change)?;
        let encoded = next.to_bytes()?;
        if let Some((id, bytes)) = object {
            self.put_archive(&id, bytes)?
        }
        self.put_catalog(Some(&head), &encoded)?;
        Ok(next)
    }
}
impl Source for Directory {
    fn catalog(&self) -> LangResult<Option<Vec<u8>>> {
        read_optional(&self.0.join("catalog.json"), MAX_CATALOG)
    }
    fn archive(&self, id: &str, limit: usize) -> LangResult<Option<Vec<u8>>> {
        read_optional(&self.path(id)?, limit.min(MAX_ARCHIVE))
    }
}
impl Target for Directory {
    fn put_archive(&self, id: &str, bytes: &[u8]) -> LangResult<()> {
        if bytes.is_empty() || bytes.len() > MAX_ARCHIVE || fingerprint(bytes) != id {
            return Err("object hash or length mismatch".into());
        }
        let path = self.path(id)?;
        let _lock = lock(&self.0)?;
        if let Some(prior) = read_optional(&path, bytes.len())? {
            if prior != bytes {
                return Err("immutable registry content conflict".into());
            }
            return Ok(());
        }
        write(&path, bytes, false)
    }
    fn put_catalog(&self, previous: Option<&[u8]>, bytes: &[u8]) -> LangResult<()> {
        if bytes.is_empty() || bytes.len() > MAX_CATALOG {
            return Err("catalog size limit".into());
        }
        let _lock = lock(&self.0)?;
        if self.catalog()?.as_deref() != previous {
            return Err("registry changed during publish".into());
        }
        write(&self.0.join("catalog.json"), bytes, true)
    }
}

// Keep the original cache scope through planned key changes. An old
// client then sees the new signature on its next freshness check, and
// an offline client can continue using verified content-addressed objects.
fn scope(trust: &Trust, root: &Path) -> LangResult<Directory> {
    trust.validate()?;
    let first = trust
        .retired_authorities
        .first()
        .unwrap_or(&trust.authority);
    let name = fingerprint(format!("{}\0{}", trust.registry, first).as_bytes());
    Directory::create(&root.join(name))
}

fn clock_floor(cache: &Directory, now: u64) -> LangResult<u64> {
    let Some(b) = read_optional(&cache.0.join("observed.json"), 32)? else {
        return Ok(0);
    };
    let prior: u64 = decode(&b, 32)?;
    if now < prior {
        return Err("registry clock moved backwards since last successful admission".into());
    }
    Ok(prior)
}
fn observe(cache: &Directory, prior: u64, now: u64) -> LangResult<()> {
    if now > prior {
        write(
            &cache.0.join("observed.json"),
            now.to_string().as_bytes(),
            true,
        )?;
    }
    Ok(())
}

impl Directory {
    /// Serialize publication with ordinary edits. Save a portable transition
    /// before replacing the public catalog. Distribution is a host choice.
    pub fn rotate(
        &self,
        old: &dyn Signer,
        new: &dyn Signer,
        now: u64,
        ttl: Option<u64>,
        output: &Path,
    ) -> LangResult<AuthorityRotation> {
        let _lock = lock(&self.0)?;
        let current = SignedCatalog::from_bytes(&self.catalog()?.ok_or("missing signed catalog")?)?;
        let ttl = ttl.unwrap_or(
            current
                .catalog
                .expires
                .saturating_sub(current.catalog.issued),
        );
        let rotation = AuthorityRotation::issue(&current, old, new, now, ttl)?;
        let next = rotation.next.to_bytes()?;
        write(output, &rotation.to_bytes()?, false)?;
        write(&self.0.join("catalog.json"), &next, true)?;
        Ok(rotation)
    }
}

/// Advance a cache without downloading or executing any package. Commit
/// under the existing writer lock and invalidate prior live clients.
pub fn refresh_checkpoint(
    trust: &Trust,
    root: &Path,
    now: u64,
    bytes: &[u8],
) -> LangResult<VerifiedCatalog> {
    let cache = scope(trust, root)?;
    let _guard = lock(&cache.0)?;
    let floor = clock_floor(&cache, now)?;
    let path = cache.0.join("checkpoint.json");
    let prior = read_optional(&path, MAX_CATALOG)?
        .as_deref()
        .map(SignedCatalog::from_bytes)
        .transpose()?;
    let checked = SignedCatalog::from_bytes(bytes)?.verify(trust, now, prior.as_ref())?;
    observe(&cache, floor, now)?;
    write(&path, &checked.snapshot().to_bytes()?, true)?;
    Ok(checked)
}

/// Save the new head before handing out replacement trust. On interruption
/// a caller can submit the same valid rotation again with its old policy.
pub fn adopt_rotation(
    trust: &Trust,
    root: &Path,
    now: u64,
    rotation: &AuthorityRotation,
    latest: Option<&SignedCatalog>,
) -> LangResult<Trust> {
    let cache = scope(trust, root)?;
    let _guard = lock(&cache.0)?;
    let floor = clock_floor(&cache, now)?;
    let path = cache.0.join("checkpoint.json");
    let prior = read_optional(&path, MAX_CATALOG)?
        .as_deref()
        .map(SignedCatalog::from_bytes)
        .transpose()?;
    let (policy, checked) = rotation.verify(trust, now, prior.as_ref(), latest)?;
    if serde_json::to_vec(&policy)
        .map_err(|e| e.to_string())?
        .len()
        > 1 << 20
    {
        return Err("rotated trust exceeds host policy size limit".into());
    }
    observe(&cache, floor, now)?;
    write(&path, &checked.snapshot().to_bytes()?, true)?;
    Ok(policy)
}

// A warmed native host only needs the original expiry and the recipient's
// cache checkpoint. Keep the transport, credentials and publisher data out
// of the worker processes. Copying this window never resets its timers.
#[derive(Clone)]
pub(crate) struct AdmissionWindow {
    cache: Directory,
    issued: u64,
    deadline: u64,
    observed: u64,
    started: std::time::Instant,
    checkpoint_hash: String,
}
impl AdmissionWindow {
    /// Keep a concurrent refresh or rotation from overtaking a local commit.
    /// This lock is non-blocking. Never hold it across application callbacks.
    pub(crate) fn lock_checkpoints(
        &self,
        other: Option<&Self>,
    ) -> LangResult<(File, Option<File>)> {
        let first = lock(&self.cache.0)?;
        let second = other
            .filter(|w| w.cache.0 != self.cache.0)
            .map(|w| lock(&w.cache.0))
            .transpose()?;
        Ok((first, second))
    }

    fn ensure_fresh(&self, now: u64) -> LangResult<()> {
        self.check_clock(now)?;
        let current = read(&self.cache.0.join("checkpoint.json"), MAX_CATALOG)?;
        if fingerprint(&current) != self.checkpoint_hash {
            return Err("registry checkpoint changed, refresh before admission".into());
        }
        Ok(())
    }
    fn check_clock(&self, now: u64) -> LangResult<()> {
        if now < self.observed
            || now < self.issued
            || now >= self.deadline
            || self
                .observed
                .saturating_add(self.started.elapsed().as_secs())
                >= self.deadline
        {
            return Err("registry admission window has expired".into());
        }
        Ok(())
    }

    pub(crate) fn current(&self) -> LangResult<u64> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_secs();
        clock_floor(&self.cache, now)?;
        self.ensure_fresh(now)?;
        Ok(now)
    }
}

/// Local checkpoints are scoped to the pinned authority and registry ID, never
/// to the source URL. Switching mirrors therefore retains rollback protection.
pub struct Client<'a> {
    source: Option<&'a dyn Source>,
    catalog: VerifiedCatalog,
    window: AdmissionWindow,
}
impl<'a> Client<'a> {
    pub fn connect(
        source: Option<&'a dyn Source>,
        trust: &Trust,
        cache: &Path,
        now: u64,
    ) -> LangResult<Self> {
        let started = std::time::Instant::now();
        let cache = scope(trust, cache)?;
        let offline = if source.is_none() {
            Some(trust.offline()?)
        } else {
            None
        };
        let trust = offline.as_ref().unwrap_or(trust);
        let candidate = source
            .map(|s| {
                s.catalog()?
                    .ok_or_else(|| "registry has no catalog".to_string())
            })
            .transpose()?;
        let _lock = lock(&cache.0)?;
        let floor = clock_floor(&cache, now)?;
        let path = cache.0.join("checkpoint.json");
        let saved = read_optional(&path, MAX_CATALOG)?;
        let bytes = candidate
            .as_deref()
            .or(saved.as_deref())
            .ok_or("no offline checkpoint for this trust anchor")?;
        // Avoid decoding an identical checkpoint twice. All signatures,
        // revocations, and the current local policy are always rechecked.
        let same = saved.as_deref() == Some(bytes);
        let previous = if same {
            None
        } else {
            saved
                .as_deref()
                .map(SignedCatalog::from_bytes)
                .transpose()?
        };
        let catalog = SignedCatalog::from_bytes(bytes)?.verify(trust, now, previous.as_ref())?;
        observe(&cache, floor, now)?;
        // Commit a newer revocation even if the requested package is rejected.
        let checkpoint_hash = if same {
            fingerprint(bytes)
        } else {
            let checkpoint = catalog.snapshot().to_bytes()?;
            write(&path, &checkpoint, true)?;
            fingerprint(&checkpoint)
        };
        let c = &catalog.snapshot().catalog;
        let deadline = c
            .expires
            .min(c.issued.saturating_add(trust.max_age_seconds));
        let window = AdmissionWindow {
            cache,
            issued: c.issued,
            deadline,
            observed: now,
            started,
            checkpoint_hash,
        };
        let client = Self {
            source,
            catalog,
            window,
        };
        // The writer lock still covers the checkpoint that was just hashed.
        client.check_clock(now)?;
        Ok(client)
    }
    /// The supplied wall time can only shorten an admission. A retained client
    /// also checks monotonic elapsed time and a shared on-disk checkpoint.
    pub fn ensure_fresh(&self, now: u64) -> LangResult<()> {
        self.window.ensure_fresh(now)
    }
    pub(super) fn check_clock(&self, now: u64) -> LangResult<()> {
        self.window.check_clock(now)
    }
    pub(crate) fn window(&self) -> AdmissionWindow {
        self.window.clone()
    }
    pub fn verify_archive(&self, bytes: &[u8]) -> LangResult<Receipt> {
        let receipt = self.catalog.verify_archive(bytes)?;
        self.ensure_fresh(self.window.observed)?;
        Ok(receipt)
    }
    pub fn verify_package(&self, bytes: &[u8], package_sha256: &str) -> LangResult<Receipt> {
        let receipt = self.catalog.verify_package(bytes, package_sha256)?;
        self.ensure_fresh(self.window.observed)?;
        Ok(receipt)
    }
    /// Check transport provenance for either format. This never authorizes execution.
    pub fn verify_object(&self, bytes: &[u8]) -> LangResult<Receipt> {
        let receipt = self.catalog.verify_object(bytes)?;
        self.ensure_fresh(self.window.observed)?;
        Ok(receipt)
    }
    /// Release typed data only if the same checkpoint is still current.
    pub fn load_data(
        &self,
        profile: &data::Profile,
        bytes: &[u8],
        pin: Option<&str>,
    ) -> LangResult<data::VerifiedData> {
        let data = profile.open(&self.catalog, bytes, pin)?;
        self.ensure_fresh(self.window.observed)?;
        Ok(data)
    }
    /// Read-only point-in-time metadata. Recheck freshness before committing a change.
    pub fn catalog(&self) -> &VerifiedCatalog {
        &self.catalog
    }
    pub fn fetch(
        &self,
        name: &str,
        version: &VersionReq,
        pin: Option<&str>,
    ) -> LangResult<(Vec<u8>, Receipt)> {
        let value = self.fetch_object(name, version, pin)?;
        if value.1.release.format != FORMAT {
            return Err("expected a source archive, found a data pack".into());
        }
        Ok(value)
    }
    /// Fetch signed bytes for storage. No schema admission or source execution.
    pub fn fetch_object(
        &self,
        name: &str,
        version: &VersionReq,
        pin: Option<&str>,
    ) -> LangResult<(Vec<u8>, Receipt)> {
        let value = self.fetch_inner(name, version, pin)?;
        self.ensure_fresh(self.window.observed)?;
        Ok(value)
    }
    fn fetch_inner(
        &self,
        name: &str,
        version: &VersionReq,
        pin: Option<&str>,
    ) -> LangResult<(Vec<u8>, Receipt)> {
        let a = match pin {
            Some(id) => {
                let release = self.catalog.pinned(id)?;
                let p = &release.release.package;
                if p.name != name || !version.matches(&p.version) {
                    return Err("pinned archive does not satisfy the request".into());
                }
                release
            }
            None => self.catalog.select(name, version)?,
        };
        let hash = &a.release.sha256;
        let limit = a.release.bytes as usize;
        if let Some(bytes) = self.window.cache.archive(hash, limit)? {
            let receipt = self.catalog.verify_object(&bytes)?;
            return Ok((bytes, receipt));
        }
        let source = self.source.ok_or("archive unavailable offline")?;
        let bytes = source
            .archive(hash, limit)?
            .ok_or("missing release object")?;
        if bytes.len() != limit || fingerprint(&bytes) != *hash {
            return Err("downloaded archive does not match signed release".into());
        }
        let receipt = self.catalog.verify_object(&bytes)?;
        self.window.cache.put_archive(hash, &bytes)?;
        Ok((bytes, receipt))
    }
}

/// Replicate only signed public objects, followed by the exact authenticated
/// catalog. This never walks or uploads a local directory recursively.
pub fn mirror(client: &Client<'_>, target: &dyn Target) -> LangResult<usize> {
    client.ensure_fresh(client.window.observed)?;
    let old = target.catalog()?;
    let current = client.catalog.snapshot();
    let policy = Trust::new(
        current.catalog.registry.clone(),
        current.catalog.authority.clone(),
    );
    if let Some(bytes) = &old {
        let previous = SignedCatalog::from_bytes(bytes)?;
        previous.authenticate(&policy)?;
        current.progresses(&previous)?;
    }
    let mut full = policy;
    full.max_archive_bytes = MAX_ARCHIVE as u32;
    let active = VerifiedCatalog::admit(current.clone(), &full);
    let mut written = 0;
    for a in active.entries() {
        let r = &a.release;
        client.catalog.pinned(&r.sha256)?;
        let (bytes, _) = client.fetch_inner(
            &r.package.name,
            &VersionReq::parse(&format!("={}", r.package.version)).map_err(|e| e.to_string())?,
            Some(&r.sha256),
        )?;
        target.put_archive(&r.sha256, &bytes)?;
        let saved = target
            .archive(&r.sha256, bytes.len())?
            .ok_or("missing replicated archive")?;
        if bytes != saved {
            return Err("replicated archive differs".into());
        }
        written += 1;
    }
    client.ensure_fresh(client.window.observed)?;
    let bytes = current.to_bytes()?;
    if old.as_deref() != Some(&bytes) {
        target.put_catalog(old.as_deref(), &bytes)?;
    }
    if target.catalog()?.as_deref() != Some(&bytes) {
        return Err("published catalog could not be verified".into());
    }
    Ok(written)
}

fn vendor_component(component: &str) -> LangResult<()> {
    // Archive::validate already checked separators and dot components. Also
    // refuse reserved DOS names to keep vendored trees portable across hosts.
    let stem = component
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if matches!(stem.as_str(), "aux" | "con" | "prn" | "nul")
        || (stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit()
    {
        return Err("nonportable reserved path in vendored source".into());
    }
    Ok(())
}
impl Client<'_> {
    /// Materialize a reviewed dependency closure for the existing offline
    /// resolver. Never merge with a populated working tree or invoke a compiler.
    pub fn vendor(
        &self,
        name: &str,
        version: &VersionReq,
        pin: Option<&str>,
        output: &Path,
    ) -> LangResult<Receipt> {
        if output.file_name().is_none() || output.try_exists().map_err(failure)? {
            return Err("choose a fresh directory for verified dependencies".into());
        }
        let dir = parent(output);
        directory(dir)?;
        let (bytes, receipt) = self.fetch(name, version, pin)?;
        let archive: Archive = decode(&bytes, MAX_ARCHIVE)?;
        archive.validate(ModuleLimits::DEVELOPMENT)?;
        let stage = dir.join(format!(".ink-{}-vendor", hex(&random::<16>()?)));
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new()
                .mode(0o700)
                .create(&stage)
                .map_err(failure)?;
        }
        #[cfg(not(unix))]
        fs::create_dir(&stage).map_err(failure)?;
        let outcome = (|| {
            for unit in std::iter::once(&archive.root).chain(archive.dependencies.values()) {
                let m = &unit.manifest;
                vendor_component(&m.name)?;
                let folder = stage.join(&m.name).join(m.version.to_string());
                fs::create_dir_all(&folder).map_err(failure)?;
                let manifest = serde_json::to_vec_pretty(m).map_err(|e| e.to_string())?;
                fresh(&folder.join("ink.json"))?
                    .write_all(&manifest)
                    .map_err(failure)?;
                for (name, source) in &unit.sources {
                    for component in name.split('/') {
                        vendor_component(component)?
                    }
                    let path = folder.join(name);
                    fs::create_dir_all(parent(&path)).map_err(failure)?;
                    fresh(&path)?
                        .write_all(source.as_bytes())
                        .map_err(failure)?;
                }
            }
            fresh(&stage.join(".ink-archive.inkpkg"))?
                .write_all(&bytes)
                .map_err(failure)?;
            let report = serde_json::to_vec_pretty(&receipt).map_err(|e| e.to_string())?;
            fresh(&stage.join(".ink-receipt.json"))?
                .write_all(&report)
                .map_err(failure)?;
            self.ensure_fresh(self.window.observed)?;
            if output.try_exists().map_err(failure)? {
                return Err("vendor destination changed".into());
            }
            fs::rename(&stage, output).map_err(failure)?;
            Ok(receipt)
        })();
        if outcome.is_err() {
            let _ = fs::remove_dir_all(&stage);
        }
        outcome
    }
}
