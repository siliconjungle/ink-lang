//! Signed, data-only releases. The receiving application provisions its own
//! schemas and limits. The payload supplies only typed values and local links.
//! No source parser, compiler, migration, interpreter or callback runs here.
use super::*;
use crate::portable::{Catalog as Schemas, Definition, Document};
use ink_core::snapshot_wire::Layout;
use serde_json::Value;

pub const RELEASE: u32 = 2;
pub(super) const MAGIC: &[u8; 8] = b"INKDATA1";
const HEADER_LIMIT: usize = 4096;
const POLICY_LIMIT: usize = 1 << 20;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    name: String,
    version: Version,
}
impl Header {
    fn bytes(&self) -> LangResult<Vec<u8>> {
        if !packages::valid_name(&self.name) || !version_ok(&self.version) {
            return Err("invalid data package identity".into());
        }
        serde_json::to_vec(self).map_err(|e| e.to_string())
    }
}

fn split(bytes: &[u8]) -> LangResult<(Header, &[u8])> {
    if bytes.len() > MAX_ARCHIVE || !bytes.starts_with(MAGIC) || bytes.len() < 12 {
        return Err("expected a bounded INKDATA1 pack".into());
    }
    let len = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    let (meta, body) = bytes[12..]
        .split_at_checked(len)
        .ok_or("truncated data pack")?;
    let header: Header = decode(meta, HEADER_LIMIT)?;
    if header.bytes()? != meta || !body.starts_with(b"INKPORT1") {
        return Err("invalid data envelope".into());
    }
    Ok((header, body))
}

/// Publication authenticates the envelope. Only the destination knows which
/// records it accepts, and must still validate the entire document.
pub(super) fn describe(bytes: &[u8], publisher: &str) -> LangResult<Release> {
    let (h, _) = split(bytes)?;
    let sha256 = fingerprint(bytes);
    let release = Release {
        format: RELEASE,
        publisher: publisher.into(),
        package: Binding {
            name: h.name,
            version: h.version,
            unit_sha256: sha256.clone(),
        },
        sha256,
        bytes: bytes.len() as u32,
        dependencies: vec![],
    };
    release.validate()?;
    Ok(release)
}

/// This policy belongs to the reader, never to the downloaded pack.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub format: u32,
    pub package: String,
    pub versions: VersionReq,
    pub max_bytes: usize,
    pub max_records: usize,
    pub max_links: usize,
    /// Total decoded JSON nodes, with the same bound applied during wire decoding.
    pub max_values: usize,
    pub types: Vec<AllowedType>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AllowedType {
    pub type_id: String,
    pub schema: u32,
    pub role: String,
    pub max_records: usize,
}

/// JSON authoring input and normalized decoded output. Links refer only to
/// records in this pack. Keys are opaque identifiers, never filesystem paths.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub key: String,
    pub type_id: String,
    pub schema: u32,
    #[serde(default)]
    pub links: Vec<String>,
    pub value: Value,
}

/// No host state has changed. Apply application-specific semantic checks
/// before accepting the complete set, for example ranges and graph rules.
pub struct VerifiedData {
    pub receipt: Receipt,
    pub document: Document,
    pub items: Vec<Item>,
}
impl VerifiedData {
    /// A trusted host chooses the roots after verifying the entire pack.
    /// Retain the receipt for the full original data release.
    pub fn select<'a>(mut self, roots: impl IntoIterator<Item = &'a str>) -> LangResult<Self> {
        self.document = self.document.select(roots)?;
        if self.document.entries.is_empty() {
            return Err("empty signed selection".into());
        }
        self.items
            .retain(|i| self.document.entries.contains_key(&i.key));
        Ok(self)
    }
}

struct Codec {
    definition: Definition,
    layout: Layout,
    max_records: usize,
}
pub struct Profile {
    policy: Policy,
    codecs: BTreeMap<String, BTreeMap<u32, Codec>>,
}

pub(crate) fn charge(v: &Value, left: &mut usize) -> LangResult<()> {
    *left = left.checked_sub(1).ok_or("data value budget exhausted")?;
    match v {
        Value::Array(a) => a.iter().try_for_each(|v| charge(v, left)),
        Value::Object(o) => o.values().try_for_each(|v| charge(v, left)),
        _ => Ok(()),
    }
}

/// Validate one host-provided release closure at a time. Each version may
/// import a different set of dependencies. Never merge their symbol tables.
pub(crate) fn import_interfaces(schemas: &mut Schemas, api: &[u8]) -> LangResult<()> {
    let files: Vec<packages::Interface> =
        if api.iter().find(|c| !c.is_ascii_whitespace()) == Some(&b'[') {
            decode(api, MAX_CATALOG)?
        } else {
            vec![decode(api, MAX_CATALOG)?]
        };
    let mut by_name = BTreeMap::new();
    for file in files {
        file.validate_metadata()?;
        if by_name.insert(file.name.clone(), file).is_some() {
            return Err("duplicate host interface".into());
        }
    }
    for file in by_name.values() {
        for (name, digest) in &file.imports {
            if by_name.get(name).map(|api| &api.api_sha256) != Some(digest) {
                return Err("missing or different host interface".into());
            }
        }
    }
    schemas.import(&by_name)
}

impl Profile {
    /// Read an application-provided .inki file or array of .inki files.
    /// Digests detect inconsistency. The host must provision trusted metadata.
    pub fn from_interface(policy: &[u8], api: &[u8]) -> LangResult<Self> {
        let policy = decode(policy, POLICY_LIMIT)?;
        let mut schemas = Schemas::default();
        import_interfaces(&mut schemas, api)?;
        Self::new(policy, &schemas)
    }

    /// Freeze only the selected schemas. A portable migration registered in
    /// the source catalog cannot be chosen or invoked by a pack.
    pub fn new(policy: Policy, schemas: &Schemas) -> LangResult<Self> {
        if policy.format != FORMAT
            || !packages::valid_name(&policy.package)
            || !(1..=MAX_ARCHIVE).contains(&policy.max_bytes)
            || !(1..=65_536).contains(&policy.max_records)
            || policy.max_links > 262_144
            || !(1..=250_000).contains(&policy.max_values)
            || !(1..=1024).contains(&policy.types.len())
        {
            return Err("invalid data policy or limits".into());
        }
        let mut codecs: BTreeMap<String, BTreeMap<u32, Codec>> = BTreeMap::new();
        for t in &policy.types {
            let d = schemas
                .definition(&t.type_id, t.schema)
                .ok_or("unknown host schema")?;
            if d.role != t.role || !(1..=policy.max_records).contains(&t.max_records) {
                return Err("invalid data role or type limit".into());
            }
            let codec = Codec {
                definition: d.clone(),
                layout: d.layout()?,
                max_records: t.max_records,
            };
            if codecs
                .entry(t.type_id.clone())
                .or_default()
                .insert(t.schema, codec)
                .is_some()
            {
                return Err("duplicate data type rule".into());
            }
        }
        Ok(Self { policy, codecs })
    }
    pub fn max_bytes(&self) -> usize {
        self.policy.max_bytes
    }
    fn codec(&self, id: &str, schema: u32) -> LangResult<&Codec> {
        self.codecs
            .get(id)
            .and_then(|map| map.get(&schema))
            .ok_or_else(|| "type or schema is not allowed by data policy".into())
    }
    fn items(&self, doc: &Document, collect: bool) -> LangResult<Vec<Item>> {
        if doc.revision != 0
            || doc.entries.is_empty()
            || doc.entries.len() > self.policy.max_records
        {
            return Err("expected a nonempty, revision-zero data document within budget".into());
        }
        let mut counts = BTreeMap::new();
        let mut values = self.policy.max_values;
        let mut links = self.policy.max_links;
        let mut out = Vec::with_capacity(if collect { doc.entries.len() } else { 0 });
        for (key, r) in &doc.entries {
            let codec = self.codec(&r.type_id, r.schema)?;
            let count = counts.entry((&r.type_id, r.schema)).or_insert(0usize);
            *count += 1;
            if *count > codec.max_records {
                return Err("data type record budget exhausted".into());
            }
            links = links
                .checked_sub(r.links.len())
                .ok_or("data link budget exhausted")?;
            let value = codec.definition.decode_with(&codec.layout, r, values)?;
            charge(&value, &mut values)?;
            if !collect {
                continue;
            }
            out.push(Item {
                key: key.clone(),
                type_id: r.type_id.clone(),
                schema: r.schema,
                links: r.links.iter().cloned().collect(),
                value,
            });
        }
        Ok(out)
    }

    /// Deterministic authoring. The pack is unsigned until registry signing.
    pub fn pack(&self, version: Version, items: Vec<Item>) -> LangResult<Vec<u8>> {
        if !self.policy.versions.matches(&version) || items.len() > self.policy.max_records {
            return Err("data version or record count outside policy".into());
        }
        let meta = Header {
            name: self.policy.package.clone(),
            version,
        }
        .bytes()?;
        let mut doc = Document::default();
        let mut remaining = self.policy.max_bytes;
        for item in items {
            let codec = self.codec(&item.type_id, item.schema)?;
            let mut r = codec.definition.encode_with(&codec.layout, item.value)?;
            remaining = remaining
                .checked_sub(r.data.len())
                .ok_or("data pack byte limit")?;
            for link in item.links {
                if !r.links.insert(link) {
                    return Err("duplicate data link".into());
                }
            }
            if doc.entries.insert(item.key, r).is_some() {
                return Err("duplicate data key".into());
            }
        }
        let body = doc.encode()?;
        if 12 + meta.len() + body.len() > self.policy.max_bytes {
            return Err("data pack byte limit".into());
        }
        self.items(&doc, false)?;
        let mut bytes = MAGIC.to_vec();
        bytes.extend_from_slice(&(meta.len() as u32).to_le_bytes());
        bytes.extend(meta);
        bytes.extend(body);
        Ok(bytes)
    }

    /// Admission against an already authenticated point-in-time catalog. This
    /// path deliberately never falls back to the source archive decoder.
    pub fn open(
        &self,
        catalog: &VerifiedCatalog,
        bytes: &[u8],
        pin: Option<&str>,
    ) -> LangResult<VerifiedData> {
        let (receipt, document, _) = self.authenticate_document(catalog, bytes, pin)?;
        let items = self.items(&document, true)?;
        Ok(VerifiedData {
            receipt,
            document,
            items,
        })
    }

    /// Validate every record, then return the exact canonical document in the
    /// signed pack. The borrow cannot outlive or drift from the checked bytes.
    pub fn document<'b>(
        &self,
        catalog: &VerifiedCatalog,
        bytes: &'b [u8],
        pin: Option<&str>,
    ) -> LangResult<(Receipt, &'b [u8])> {
        let (receipt, document, body) = self.authenticate_document(catalog, bytes, pin)?;
        self.items(&document, false)?;
        Ok((receipt, body))
    }

    fn authenticate_document<'b>(
        &self,
        catalog: &VerifiedCatalog,
        bytes: &'b [u8],
        pin: Option<&str>,
    ) -> LangResult<(Receipt, Document, &'b [u8])> {
        if bytes.len() > self.policy.max_bytes || !bytes.starts_with(MAGIC) {
            return Err("expected a bounded INKDATA1 pack".into());
        }
        let digest = fingerprint(bytes);
        if pin.is_some_and(|s| s != digest) {
            return Err("data pack pin mismatch".into());
        }
        let a = catalog.pinned(&digest)?;
        let r = &a.release;
        if r.format != RELEASE
            || r.bytes as usize != bytes.len()
            || r.package.name != self.policy.package
            || !self.policy.versions.matches(&r.package.version)
        {
            return Err("signed release does not satisfy data policy".into());
        }
        // The catalog has already authenticated this exact digest, package,
        // kind, publisher and length, and checked revocations and local policy.
        let (h, body) = split(bytes)?;
        if h.name != r.package.name || h.version != r.package.version {
            return Err("data header differs from signed identity".into());
        }
        let document =
            Document::decode_limited(body, self.policy.max_records, self.policy.max_links)?;
        Ok((catalog.receipt(a), document, body))
    }
}
