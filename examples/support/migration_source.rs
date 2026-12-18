//! A private, disposable static registry for the portable worker example and tests.
//! Real clients pin a reviewed digest and operator out of band. They never
//! generate, download or need either of the publishers' private keys.
use semver::VersionReq;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use verified_language::{
    package_registry::{Attestation, Change, Client, Directory, Grant, KeyFile, Signer, Trust},
    packages,
    portable::isolated::{Edge, Member},
    sandbox::{Policy, Rights},
    LangResult,
};

const NAME: &str = "sample.migrations";
pub fn now() -> LangResult<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|t| t.as_secs())
        .map_err(|e| e.to_string())
}
struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
pub struct Fixture {
    root: Temp,
    operator: KeyFile,
    origin: Directory,
    trust: Trust,
    pub publisher: String,
    pub bytes: Vec<u8>,
    pub pin: String,
    pub transport: String,
}
impl Fixture {
    pub fn publish() -> LangResult<Self> {
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).map_err(|_| "missing OS randomness")?;
        let path =
            std::env::temp_dir().join(format!("ink-transfer-{:032x}", u128::from_le_bytes(nonce)));
        let mut dir = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut dir, 0o700);
        dir.create(&path).map_err(|e| e.to_string())?;
        let root = Temp(path);
        let operator = KeyFile::generate(&root.0.join("operator"))?;
        let author = KeyFile::generate(&root.0.join("author"))?;
        let publisher = author.public_key();
        let base = root.0.join("origin");
        let trust =
            Directory::initialize(&base, "example.transfers".into(), &operator, now()?, 3600)?;
        let origin = Directory::open(&base)?;
        origin.update(
            &operator,
            now()?,
            None,
            Change::Grant(Grant {
                package: NAME.into(),
                publisher: publisher.clone(),
            }),
            None,
        )?;
        let archive = packages::open(Path::new("examples/packages/migrate"), None)?;
        let pin = archive.identity()?;
        // Match the file emitted by ink package pack. Its formatting has no
        // bearing on the independent canonical policy pin.
        let mut bytes = serde_json::to_vec_pretty(&archive).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        let signed = Attestation::sign(&bytes, &author)?;
        let transport = signed.release.sha256.clone();
        origin.update(
            &operator,
            now()?,
            None,
            Change::Publish(signed),
            Some(&bytes),
        )?;

        // Fetch while connected. Reopen the signed checkpoint and pinned bytes
        // offline before starting any worker.
        let cache = root.0.join("cache");
        let version = VersionReq::parse("=1.0.0").map_err(|e| e.to_string())?;
        Client::connect(Some(&origin), &trust, &cache, now()?)?.fetch(
            NAME,
            &version,
            Some(&transport),
        )?;
        let (bytes, _) = Client::connect(None, &trust, &cache, now()?)?.fetch(
            NAME,
            &version,
            Some(&transport),
        )?;
        Ok(Self {
            root,
            operator,
            origin,
            trust,
            publisher,
            bytes,
            pin,
            transport,
        })
    }
    pub fn dir(&self) -> &Path {
        &self.root.0
    }
    pub fn offline(&self) -> LangResult<Client<'static>> {
        Client::connect(None, &self.trust, &self.dir().join("cache"), now()?)
    }
    /// Issue a separate grant to a second publisher. The application keeps
    /// its own copy of the approved digest for offline replay.
    pub fn publish_data(&self, bytes: &[u8]) -> LangResult<(String, String)> {
        let author = KeyFile::generate(&self.dir().join("data-author"))?;
        let publisher = author.public_key();
        let signed = Attestation::sign(bytes, &author)?;
        let name = signed.release.package.name.clone();
        let version = semver::VersionReq::parse(&format!("={}", signed.release.package.version))
            .map_err(|e| e.to_string())?;
        let pin = signed.release.sha256.clone();
        self.origin.update(
            &self.operator,
            now()?,
            None,
            Change::Grant(Grant {
                package: name.clone(),
                publisher: publisher.clone(),
            }),
            None,
        )?;
        self.origin.update(
            &self.operator,
            now()?,
            None,
            Change::Publish(signed),
            Some(bytes),
        )?;
        let cache = self.dir().join("cache");
        Client::connect(Some(&self.origin), &self.trust, &cache, now()?)?.fetch_object(
            &name,
            &version,
            Some(&pin),
        )?;
        if self.offline()?.fetch_object(&name, &version, Some(&pin))?.0 != bytes {
            return Err("offline data pack changed".into());
        }
        Ok((pin, publisher))
    }
    pub fn revoke(&self) -> LangResult<()> {
        self.revoke_publisher(&self.publisher, &self.transport)
    }
    pub fn revoke_publisher(&self, publisher: &str, pin: &str) -> LangResult<()> {
        self.origin.update(
            &self.operator,
            now()?,
            None,
            Change::RevokePublisher(publisher.to_owned()),
            None,
        )?;
        let latest = Client::connect(
            Some(&self.origin),
            &self.trust,
            &self.dir().join("cache"),
            now()?,
        )?;
        if latest.catalog().pinned(pin).is_ok() {
            return Err("revoked release still accepted".into());
        }
        Ok(())
    }
    pub fn bindings(&self, id: &str) -> BTreeMap<Edge, Member<'_>> {
        BTreeMap::from([(
            (id.into(), 1),
            Member {
                archive: &self.bytes,
                policy: Policy {
                    package_sha256: self.pin.clone(),
                    entries: BTreeMap::from([("upgrade".into(), Rights::default())]),
                    channels: BTreeMap::new(),
                    limits: Default::default(),
                },
            },
        )])
    }
}
