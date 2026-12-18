//! Shared bounded staging for the signed reader and executable Web worker.
//! The worker returns an exact proposed document. Storage and external
//! effects remain with the application after its own admission check.
use super::{Reply, Result};
use crate::{
    package_registry::{
        data::{Item, VerifiedData},
        Receipt,
    },
    portable::{Catalog, Decision, Document, Plan},
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::{self, Write};

const MIB: usize = 1 << 20;

// Keep the JSON receipt and the binary candidate together within one frame.
struct Bounded(Vec<u8>);
impl Write for Bounded {
    fn write(&mut self, chunk: &[u8]) -> io::Result<usize> {
        if chunk.len() > 8 * MIB - self.0.len() {
            return Err(io::Error::other("transfer review limit"));
        }
        self.0.extend_from_slice(chunk);
        Ok(chunk.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Serialize)]
pub(super) struct Binding {
    pub type_id: String,
    pub from: u32,
    pub entry: String,
    pub package_sha256: String,
    pub receipt: Receipt,
}

#[derive(Serialize)]
struct Preview<'a> {
    source: &'a Receipt,
    items: &'a [Item],
    converters: &'a [Binding],
    plan: Option<&'a Plan>,
    previous_sha256: Option<String>,
}

#[derive(Serialize)]
struct Review<'a> {
    #[serde(flatten)]
    preview: Preview<'a>,
    upgraded: Vec<Item>,
    document_sha256: String,
    document_bytes: usize,
    records: usize,
    revision: String,
}

pub(super) struct Import<'a> {
    pub source: VerifiedData,
    destination: Document,
    previous: &'a [u8],
}
impl<'a> Import<'a> {
    /// Validate a host-supplied base independently from the data pack. No
    /// existing value may be sent to a converter or replaced by the pack.
    pub fn open(
        catalog: &crate::package_registry::VerifiedCatalog,
        profile: &crate::package_registry::data::Profile,
        pack: &[u8],
        pin: &str,
        roots: &[String],
        previous: &'a [u8],
    ) -> Result<Self> {
        if !(1..=4096).contains(&roots.len()) || pack.len() > 8 * MIB {
            return Err("web selection limit".into());
        }
        let source = profile
            .open(catalog, pack, Some(pin))?
            .select(roots.iter().map(String::as_str))?;
        if previous.len() > 8 * MIB || source.document.entries.len() > 4096 {
            return Err("web transfer size limit".into());
        }
        let destination = if previous.is_empty() {
            Document::default()
        } else {
            Document::decode_limited(previous, 65536, 262_144)?
        };
        if source
            .document
            .entries
            .keys()
            .any(|key| destination.entries.contains_key(key))
        {
            return Err("portable ID collision".into());
        }
        // A successful import must be a valid base for the next import. The
        // converters cannot change either the key set or the link graph.
        if destination.entries.len() + source.document.entries.len() > 65_536
            || destination
                .entries
                .values()
                .chain(source.document.entries.values())
                .map(|r| r.links.len())
                .sum::<usize>()
                > 262_144
            || destination.revision == u64::MAX
        {
            return Err("web destination record, link or revision limit".into());
        }
        Ok(Self {
            source,
            destination,
            previous,
        })
    }

    fn preview<'b>(&'b self, bindings: &'b [Binding], plan: Option<&'b Plan>) -> Preview<'b> {
        Preview {
            source: &self.source.receipt,
            items: &self.source.items,
            converters: bindings,
            plan,
            previous_sha256: (!self.previous.is_empty())
                .then(|| format!("{:x}", Sha256::digest(self.previous))),
        }
    }

    pub fn preflight(&self, bindings: &[Binding], plan: Option<&Plan>) -> Result<Reply> {
        let mut frame = Bounded(Vec::new());
        serde_json::to_writer(&mut frame, &self.preview(bindings, plan))
            .map_err(|e| e.to_string())?;
        Ok(Reply::Json(frame.0))
    }

    pub fn finish(
        &self,
        incoming: &Document,
        bindings: &[Binding],
        migration: Option<(&Catalog, &Plan)>,
    ) -> Result<Reply> {
        let mut next = self.destination.combine(incoming)?;
        next.revision = next
            .revision
            .checked_add(1)
            .ok_or("save revision exhausted")?;
        let binary = next.encode()?;
        if binary.len() > 8 * MIB {
            return Err("web destination size limit".into());
        }
        let mut upgraded = vec![];
        if let Some((catalog, plan)) = migration {
            let mut values = 250_000usize;
            for (key, decision) in &plan.decisions {
                if !matches!(decision, Decision::Upgrade { .. }) {
                    continue;
                }
                let r = &incoming.entries[key];
                let d = catalog
                    .definition(&r.type_id, r.schema)
                    .ok_or("missing converted type")?;
                let value = d.decode_with(&d.layout()?, r, values)?;
                crate::package_registry::data::charge(&value, &mut values)?;
                upgraded.push(Item {
                    key: key.clone(),
                    type_id: r.type_id.clone(),
                    schema: r.schema,
                    value,
                    links: r.links.iter().cloned().collect(),
                });
            }
        }
        let report = Review {
            preview: self.preview(bindings, migration.map(|(_, plan)| plan)),
            upgraded,
            document_sha256: format!("{:x}", Sha256::digest(&binary)),
            document_bytes: binary.len(),
            records: next.entries.len(),
            revision: next.revision.to_string(),
        };
        let mut frame = Bounded(Vec::new());
        serde_json::to_writer(&mut frame, &report).map_err(|e| e.to_string())?;
        frame.0.push(b'\n');
        frame.0.extend_from_slice(&binary);
        Ok(Reply::Save(frame.0))
    }
}
