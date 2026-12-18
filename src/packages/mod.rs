//! Offline packages. Only checked Ink source crosses the package boundary.
//! An archive has no paths on the host machine and no installation hooks.
use crate::modules::{self, Loaded, ModuleLimits, Sources};
use ink_core::LangResult;
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

mod api;
pub use api::{compare, Compatibility, Interface, Symbol};
#[cfg(not(target_arch = "wasm32"))]
mod workspace;
#[cfg(not(target_arch = "wasm32"))]
pub use workspace::{command, open, publish, resolve};

const MAX_PACKAGES: usize = 128;
const MAX_DEPTH: usize = 32;
pub const FORMAT: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Requirement {
    pub name: String,
    pub version: VersionReq,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Schema {
    pub version: u32,
    pub role: String,
    /// Stable local key, independent of source spelling. Defaults to the export name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub format: u32,
    pub name: String,
    pub version: Version,
    pub entry: String,
    pub files: Vec<String>,
    pub exports: Vec<String>,
    #[serde(default, deserialize_with = "unique")]
    pub dependencies: BTreeMap<String, Requirement>,
    #[serde(default, deserialize_with = "unique")]
    pub schemas: BTreeMap<String, Schema>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Unit {
    pub manifest: Manifest,
    #[serde(deserialize_with = "unique")]
    pub sources: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    pub version: Version,
    pub sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Lock {
    pub format: u32,
    pub root: String,
    #[serde(deserialize_with = "unique")]
    pub requirements: BTreeMap<String, Requirement>,
    #[serde(deserialize_with = "unique")]
    pub packages: BTreeMap<String, Pin>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Archive {
    pub format: u32,
    pub root: Unit,
    #[serde(deserialize_with = "unique")]
    pub dependencies: BTreeMap<String, Unit>,
    pub lock: Lock,
}

pub(crate) fn unique<'de, D, V>(deserializer: D) -> Result<BTreeMap<String, V>, D::Error>
where
    D: serde::Deserializer<'de>,
    V: Deserialize<'de>,
{
    struct UniqueMap<V>(std::marker::PhantomData<V>);
    impl<'de, V: Deserialize<'de>> serde::de::Visitor<'de> for UniqueMap<V> {
        type Value = BTreeMap<String, V>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("an object without duplicate keys")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> Result<Self::Value, A::Error> {
            let mut result = BTreeMap::new();
            while let Some((k, v)) = map.next_entry()? {
                if result.insert(k, v).is_some() {
                    return Err(serde::de::Error::custom("duplicate key"));
                }
            }
            Ok(result)
        }
    }
    deserializer.deserialize_map(UniqueMap(std::marker::PhantomData))
}

pub(crate) fn digest<T: Serialize>(v: &T) -> LangResult<String> {
    let bytes = serde_json::to_vec(v).map_err(|e| e.to_string())?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}
fn ident(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 128
        && key
            .bytes()
            .enumerate()
            .all(|(i, c)| c.is_ascii_alphabetic() || c == b'_' || (i > 0 && c.is_ascii_digit()))
}
pub(crate) fn valid_name(key: &str) -> bool {
    key.len() <= 96 && key.split('.').all(ident) && !key.bytes().any(|c| c.is_ascii_uppercase())
}
fn source_path(key: &str) -> bool {
    key.len() <= 512
        && key.ends_with(".ink")
        && key.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && !part.ends_with('.')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
        })
}

impl Manifest {
    pub fn validate(&self) -> LangResult<()> {
        if self.format != FORMAT || !valid_name(&self.name) || !self.version.build.is_empty() {
            return Err(
                "invalid package format, name or version (build metadata is not allowed)".into(),
            );
        }
        if self.files.len() > ModuleLimits::DEVELOPMENT.files
            || !self.files.contains(&self.entry)
            || self.files.iter().any(|f| !source_path(f))
            || self
                .files
                .iter()
                .map(|s| s.to_ascii_lowercase())
                .collect::<BTreeSet<_>>()
                .len()
                != self.files.len()
        {
            return Err(format!(
                "{}: list each safe source path, including the entry, exactly once",
                self.name
            ));
        }
        let exported=self.exports.iter().collect::<BTreeSet<_>>();
        if self.exports.len() > ink_core::core::MAX_DECLARATIONS
            || self.exports.iter().any(|k| !ident(k))
            || exported.len() != self.exports.len()
        {
            return Err(format!("{}: invalid or duplicate export", self.name));
        }
        if self.dependencies.len() > MAX_PACKAGES
            || self
                .dependencies
                .iter()
                .any(|(key, r)| !ident(key) || !valid_name(&r.name) || r.name == self.name)
        {
            return Err(format!("{}: invalid dependency", self.name));
        }
        let mut used = BTreeSet::new();
        for (name, schema) in &self.schemas {
            let key = schema.key.as_ref().unwrap_or(name);
            if !exported.contains(name)
                || !ident(key)
                || !used.insert(key)
                || schema.version == 0
                || !ident(&schema.role)
            {
                return Err(format!(
                    "{}: invalid, duplicate or unexported schema {name}",
                    self.name
                ));
            }
        }
        Ok(())
    }

    /// Persist these keys separately from a compiler's exact checked program hash.
    pub fn type_id(&self, export: &str) -> String {
        let key = self
            .schemas
            .get(export)
            .and_then(|s| s.key.as_deref())
            .unwrap_or(export);
        format!("ink:{}/v{}/{}", self.name, self.version.major, key)
    }
}

impl Unit {
    pub fn pin(&self) -> LangResult<Pin> {
        Ok(Pin {
            version: self.manifest.version.clone(),
            sha256: digest(self)?,
        })
    }
    fn validate(
        &self,
        limits: ModuleLimits,
        files: &mut usize,
        bytes: &mut usize,
    ) -> LangResult<()> {
        self.manifest.validate()?;
        if self.sources.len() != self.manifest.files.len()
            || self
                .manifest
                .files
                .iter()
                .any(|p| !self.sources.contains_key(p))
        {
            return Err(format!("{}: source inventory mismatch", self.manifest.name));
        }
        for src in self.sources.values() {
            *files = files.checked_add(1).ok_or("package file count overflow")?;
            *bytes = bytes
                .checked_add(src.len())
                .ok_or("package byte count overflow")?;
            if *files > limits.files || *bytes > limits.total_bytes || src.len() > limits.file_bytes
            {
                return Err("package source limit exceeded".into());
            }
        }
        Ok(())
    }
}

impl Archive {
    pub fn new(root: Unit, dependencies: BTreeMap<String, Unit>) -> LangResult<Self> {
        let packages = dependencies
            .iter()
            .map(|(name, unit)| Ok((name.clone(), unit.pin()?)))
            .collect::<LangResult<_>>()?;
        let lock = Lock {
            format: FORMAT,
            root: root.manifest.name.clone(),
            requirements: root.manifest.dependencies.clone(),
            packages,
        };
        Ok(Self {
            format: FORMAT,
            root,
            dependencies,
            lock,
        })
    }
    pub fn unit(&self, name: &str) -> LangResult<&Unit> {
        if name == self.root.manifest.name {
            Ok(&self.root)
        } else {
            self.dependencies
                .get(name)
                .ok_or_else(|| format!("missing package {name}"))
        }
    }
    pub fn identity(&self) -> LangResult<String> {
        digest(self)
    }
    pub fn validate(&self, limits: ModuleLimits) -> LangResult<Vec<String>> {
        let manifest = &self.root.manifest;
        if self.format != FORMAT
            || self.lock.format != FORMAT
            || self.lock.root != manifest.name
            || self.lock.requirements != manifest.dependencies
            || self.dependencies.len() != self.lock.packages.len()
            || self.dependencies.len() > MAX_PACKAGES
            || self.dependencies.contains_key(&manifest.name)
        {
            return Err("lock does not match the package manifest".into());
        }
        let (mut files, mut bytes) = (0, 0);
        self.root.validate(limits, &mut files, &mut bytes)?;
        for (name, unit) in &self.dependencies {
            unit.validate(limits, &mut files, &mut bytes)?;
            if name != &unit.manifest.name || self.lock.packages.get(name) != Some(&unit.pin()?) {
                return Err(format!("dependency {name} does not match its lock pin"));
            }
        }
        // Postorder also defines independent interface compilation order.
        fn visit<'a>(
            a: &'a Archive,
            m: &'a Manifest,
            active: &mut BTreeSet<&'a str>,
            done: &mut BTreeSet<&'a str>,
            out: &mut Vec<String>,
        ) -> LangResult<()> {
            if done.contains(m.name.as_str()) {
                return Ok(());
            }
            if active.len() >= MAX_DEPTH || !active.insert(&m.name) {
                return Err(format!("dependency cycle or excessive depth at {}", m.name));
            }
            for req in m.dependencies.values() {
                let dep = &a.unit(&req.name)?.manifest;
                if !req.version.matches(&dep.version) {
                    return Err(format!(
                        "{} requires {} {}, got {}",
                        m.name, req.name, req.version, dep.version
                    ));
                }
                visit(a, dep, active, done, out)?;
            }
            active.remove(m.name.as_str());
            done.insert(&m.name);
            out.push(m.name.clone());
            Ok(())
        }
        let mut order = Vec::new();
        visit(
            self,
            manifest,
            &mut BTreeSet::new(),
            &mut BTreeSet::new(),
            &mut order,
        )?;
        if order.len() != self.dependencies.len() + 1 {
            return Err("archive contains unreachable dependencies".into());
        }
        Ok(order)
    }

    pub fn compile(
        &self,
        limits: ModuleLimits,
    ) -> LangResult<(Loaded, BTreeMap<String, Interface>)> {
        let order = self.validate(limits)?;
        let mut interfaces = BTreeMap::new();
        for name in order {
            let m = &self.unit(&name)?.manifest;
            let entry = format!("{name}/{}", m.entry);
            let mut loaded = modules::load_from(&entry, self, limits)?;
            loaded.package_exports = Some(m.exports.iter().cloned().collect());
            let interface = api::compile(self, m, &loaded, &interfaces)?;
            interfaces.insert(name.clone(), interface);
            if name == self.root.manifest.name {
                return Ok((loaded, interfaces));
            }
        }
        Err("missing package entry".into())
    }
}

fn components(path: &Path) -> LangResult<(&str, &str)> {
    path.to_str()
        .and_then(|s| s.split_once('/'))
        .ok_or_else(|| "invalid virtual source path".into())
}
impl Sources for Archive {
    fn resolve(&self, from: Option<&Path>, import: &Path) -> LangResult<PathBuf> {
        let Some(parent) = from else {
            let (name, file) = components(import)?;
            if self.unit(name)?.manifest.entry != file {
                return Err("expected a package entry".into());
            }
            return Ok(import.into());
        };
        let (owner, file) = components(parent)?;
        let import = import.to_str().ok_or("non-UTF-8 import")?;
        if let Some(alias) = import.strip_prefix("pkg:") {
            let req = self
                .unit(owner)?
                .manifest
                .dependencies
                .get(alias)
                .ok_or_else(|| format!("{owner} has no permission to import {alias}"))?;
            let m = &self.unit(&req.name)?.manifest;
            return Ok(format!("{}/{}", m.name, m.entry).into());
        }
        let local = import.strip_prefix("./").unwrap_or(import);
        if !source_path(local) {
            return Err(format!("{owner}: unsafe import path"));
        }
        let dir = file
            .rsplit_once('/')
            .map(|(dir, _)| format!("{dir}/"))
            .unwrap_or_default();
        let full = format!("{dir}{local}");
        if !self.unit(owner)?.sources.contains_key(&full) {
            return Err(format!("{owner}: undeclared source {full}"));
        }
        Ok(format!("{owner}/{full}").into())
    }
    fn read(&self, path: &Path, _limit: usize) -> LangResult<String> {
        let (owner, file) = components(path)?;
        self.unit(owner)?
            .sources
            .get(file)
            .cloned()
            .ok_or_else(|| "missing package file".into())
    }
    fn identity(&self, path: &Path, module: &str) -> LangResult<String> {
        if path.to_str().is_some_and(|s| s.starts_with("std:")) {
            return Ok(module.to_owned());
        }
        let (name, _) = components(path)?;
        // The length prefix prevents a dotted module from impersonating a package.
        Ok(format!(
            "pkg{}.{}.v{}.{}",
            name.len(),
            name,
            self.unit(name)?.manifest.version.major,
            module
        ))
    }
    fn allow(&self, from: &Path, to: &Path, name: &str) -> bool {
        if to.to_str().is_some_and(|s| s.starts_with("std:")) {
            return true;
        }
        let (Ok((caller, _)), Ok((owner, file))) = (components(from), components(to)) else {
            return false;
        };
        caller == owner
            || self.unit(owner).is_ok_and(|u| {
                u.manifest.entry == file && u.manifest.exports.iter().any(|s| s == name)
            })
    }
    fn sealed(&self) -> bool {
        true
    }
}
