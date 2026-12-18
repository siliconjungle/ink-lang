//! Provider-independent package provenance. An author signs immutable content,
//! an operator signs the authorized catalog, and recipients supply their own
//! trust anchor and freshness policy. No verifier executes package code.
use crate::{
    modules::ModuleLimits,
    packages::{self, Archive},
    LangResult,
};
use ed25519_dalek::{Signature, VerifyingKey};
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

mod catalog;
pub mod data;
mod rotation;
pub use catalog::{Catalog, Change, Grant, Receipt, SignedCatalog, Trust, VerifiedCatalog};
pub use rotation::AuthorityRotation;
#[cfg(not(target_arch = "wasm32"))]
mod cli;
#[cfg(not(target_arch = "wasm32"))]
mod local;
#[cfg(all(not(target_arch = "wasm32"), feature = "registry-http"))]
mod transport;
#[cfg(not(target_arch = "wasm32"))]
pub use cli::command;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use cli::{gate, gate_batch};
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use local::AdmissionWindow;
#[cfg(not(target_arch = "wasm32"))]
pub use local::{
    adopt_rotation, mirror, refresh_checkpoint, Client, Directory, KeyFile, Source, Target,
};
#[cfg(all(not(target_arch = "wasm32"), feature = "registry-http"))]
pub use transport::Http;

pub const FORMAT: u32 = 1;
pub const MAX_CATALOG: usize = 8 << 20;
pub const MAX_ARCHIVE: usize = 32 << 20;
pub const MAX_ATTESTATION: usize = 64 << 10;
const CATALOG_DOMAIN: &[u8] = b"ink.catalog.v1\0";
const RELEASE_DOMAIN: &[u8] = b"ink.release.v1\0";
const MAX_SERIAL: u64 = (1u64 << 53) - 1;

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 15) as usize] as char);
    }
    out
}
fn parse_hex<const N: usize>(s: &str) -> LangResult<[u8; N]> {
    fn nibble(c: u8) -> LangResult<u8> {
        match c {
            b'0'..=b'9' => Ok(c - b'0'),
            b'a'..=b'f' => Ok(c - b'a' + 10),
            _ => Err("expected lowercase hexadecimal".into()),
        }
    }
    if s.len() != 2 * N {
        return Err(format!("expected {} hexadecimal digits", 2 * N));
    }
    let mut result = [0; N];
    for (byte, pair) in result.iter_mut().zip(s.as_bytes().chunks_exact(2)) {
        *byte = (nibble(pair[0])? << 4) | nibble(pair[1])?;
    }
    Ok(result)
}
fn fingerprint(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}
fn key(id: &str) -> LangResult<VerifyingKey> {
    let k = VerifyingKey::from_bytes(&parse_hex(id)?).map_err(|_| "invalid Ed25519 identity")?;
    if k.is_weak() {
        return Err("weak Ed25519 identity".into());
    }
    Ok(k)
}
fn message(domain: &[u8], value: &impl Serialize) -> LangResult<Vec<u8>> {
    // Fixed structs in declaration order. Only bounded ASCII tokens, strings
    // without escapes, unsigned integers, and ordered arrays occur in v1.
    let mut bytes = domain.to_vec();
    serde_json::to_writer(&mut bytes, value).map_err(|e| e.to_string())?;
    Ok(bytes)
}
fn check_signature(who: &str, msg: &[u8], signature: &str) -> LangResult<()> {
    verify_with_key(&key(who)?, msg, signature)
}
fn verify_with_key(key: &VerifyingKey, msg: &[u8], signature: &str) -> LangResult<()> {
    let sig = Signature::from_bytes(&parse_hex(signature)?);
    key.verify_strict(msg, &sig)
        .map_err(|_| "invalid Ed25519 signature".into())
}
fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8], limit: usize) -> LangResult<T> {
    if bytes.is_empty() || bytes.len() > limit {
        return Err("empty or oversized registry object".into());
    }
    // A 32 MiB source string is one value. A similarly sized array of tiny
    // strings can allocate many times its wire size before semantic checks.
    // Budget structural punctuation outside literals before deserialization.
    // Serde remains the authority on JSON syntax and duplicate properties.
    let mut string = false;
    let mut escape = false;
    let mut structure = 0usize;
    for &byte in bytes {
        if escape {
            escape = false;
            continue;
        }
        match byte {
            b'\\' if string => escape = true,
            b'"' => string = !string,
            b',' | b'{' | b'[' | b':' if !string => {
                structure += 1;
                if structure > 524_288 {
                    return Err("registry metadata structure limit".into());
                }
            }
            _ => {}
        }
    }
    serde_json::from_slice(bytes).map_err(|e| format!("invalid registry object: {e}"))
}
fn version_ok(version: &Version) -> bool {
    version.build.is_empty() && version.to_string().len() <= 192
}

/// Implement this interface with an offline device or your own signing service.
/// Neither the protocol nor the verifier needs access to private key material.
pub trait Signer {
    fn public_key(&self) -> String;
    fn sign(&self, message: &[u8]) -> LangResult<String>;
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub name: String,
    pub version: Version,
    pub unit_sha256: String,
}
impl Binding {
    fn validate(&self) -> LangResult<()> {
        if !packages::valid_name(&self.name) || !version_ok(&self.version) {
            return Err("invalid package name or version".into());
        }
        parse_hex::<32>(&self.unit_sha256)?;
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Release {
    pub format: u32,
    pub publisher: String,
    pub package: Binding,
    pub sha256: String,
    pub bytes: u32,
    /// All pinned units, including indirect imports, sorted by name.
    pub dependencies: Vec<Binding>,
}
impl Release {
    fn describe(bytes: &[u8], publisher: &str, package_pin: Option<&str>) -> LangResult<Self> {
        if bytes.starts_with(data::MAGIC) {
            if package_pin.is_some() {
                return Err("expected a source archive, found a data pack".into());
            }
            return data::describe(bytes, publisher);
        }
        let archive: Archive = decode(bytes, MAX_ARCHIVE)?;
        // Structural checks and hash binding only. The restricted compiler is
        // the sole authority over untrusted source semantics.
        archive.validate(ModuleLimits::DEVELOPMENT)?;
        if let Some(pin) = package_pin {
            // The signed transport covers the received bytes, including JSON
            // whitespace. The application pins the canonical package identity.
            if archive.identity()? != pin {
                return Err("canonical package differs from host pin".into());
            }
        }
        let root = archive.root.pin()?;
        let dependencies = archive
            .lock
            .packages
            .into_iter()
            .map(|(name, pin)| Binding {
                name,
                version: pin.version,
                unit_sha256: pin.sha256,
            })
            .collect();
        let release = Self {
            format: FORMAT,
            publisher: publisher.into(),
            package: Binding {
                name: archive.lock.root,
                version: root.version,
                unit_sha256: root.sha256,
            },
            sha256: fingerprint(bytes),
            bytes: bytes.len() as u32,
            dependencies,
        };
        release.validate()?;
        Ok(release)
    }
    fn validate(&self) -> LangResult<()> {
        if !matches!(self.format, FORMAT | data::RELEASE)
            || self.bytes == 0
            || self.bytes as usize > MAX_ARCHIVE
            || self.dependencies.len() > 128
        {
            return Err("invalid release format or limits".into());
        }
        if self.format == data::RELEASE
            && (!self.dependencies.is_empty() || self.package.unit_sha256 != self.sha256)
        {
            return Err("data releases must be self-contained".into());
        }
        self.package.validate()?;
        parse_hex::<32>(&self.sha256)?;
        let mut previous = "";
        for dep in &self.dependencies {
            dep.validate()?;
            if dep.name.as_str() <= previous || dep.name == self.package.name {
                return Err("invalid dependency ordering".into());
            }
            previous = &dep.name;
        }
        Ok(())
    }
    /// Exact signing bytes for an external signing implementation.
    pub fn signing_bytes(&self) -> LangResult<Vec<u8>> {
        let domain: &[u8] = match self.format {
            FORMAT => RELEASE_DOMAIN,
            data::RELEASE => b"ink.data.release.v1\0",
            _ => return Err("unsupported release format".into()),
        };
        message(domain, self)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Attestation {
    pub release: Release,
    pub signature: String,
}
impl Attestation {
    pub fn sign(bytes: &[u8], author: &dyn Signer) -> LangResult<Self> {
        let release = Release::describe(bytes, &author.public_key(), None)?;
        let signature = author.sign(&release.signing_bytes()?)?;
        let out = Self { release, signature };
        out.authenticate()?;
        Ok(out)
    }
    pub fn from_bytes(bytes: &[u8]) -> LangResult<Self> {
        let value: Self = decode(bytes, MAX_ATTESTATION)?;
        value.authenticate()?;
        Ok(value)
    }
    pub fn authenticate(&self) -> LangResult<()> {
        self.authenticate_with(&key(&self.release.publisher)?)
    }
    fn authenticate_with(&self, public: &VerifyingKey) -> LangResult<()> {
        self.release.validate()?;
        let message = self.release.signing_bytes()?;
        if message.len() + 256 > MAX_ATTESTATION {
            return Err("release metadata limit".into());
        }
        verify_with_key(public, &message, &self.signature)
    }
    /// Byte equality and publisher signature alone grant no catalog admission.
    pub fn check_bytes(&self, bytes: &[u8]) -> LangResult<()> {
        self.check_content(bytes, None)
    }
    fn check_content(&self, bytes: &[u8], package_pin: Option<&str>) -> LangResult<()> {
        self.authenticate()?;
        if self.release.bytes as usize != bytes.len() || fingerprint(bytes) != self.release.sha256 {
            return Err("archive length or SHA-256 mismatch".into());
        }
        if Release::describe(bytes, &self.release.publisher, package_pin)? != self.release {
            return Err("release differs from the package and its lock".into());
        }
        Ok(())
    }
}
