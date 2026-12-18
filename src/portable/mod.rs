//! Independently portable application records. Every entry has a wire checksum,
//! a stable public type ID and a schema version. Unknown entries stay opaque.
//! Executable checkpoints keep their stricter program identity unchanged.
use crate::packages::{Interface, Symbol};
use ink_core::{
    core::Type,
    snapshot_wire::{self as wire, Layout, Logical, Schema},
    LangResult,
};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

mod document;
pub use document::{Document, Record};
#[cfg(not(target_arch = "wasm32"))]
pub mod isolated;
#[cfg(not(target_arch = "wasm32"))]
mod selection;
#[cfg(not(target_arch = "wasm32"))]
pub use selection::SignedSelection;
#[cfg(not(target_arch = "wasm32"))]
mod store;
#[cfg(not(target_arch = "wasm32"))]
pub use store::{Opened, Store};
#[cfg(not(target_arch = "wasm32"))]
mod converter;
mod migration;
pub use migration::{Admission, Decision, Migration, Plan};

const MAX_VALUE: usize = 8 << 20;
const MAX_DOCUMENT: usize = 64 << 20;
const MAX_ITEMS: usize = 65_536;
const MAX_LINKS: usize = 256;
fn valid_key(s: &str) -> bool {
    !s.is_empty() && s.len() <= 512 && s.bytes().all(|b| b.is_ascii_graphic() && b != b'\\')
}
fn limits() -> wire::Limits {
    wire::Limits {
        bytes: MAX_VALUE,
        values: 250_000,
        depth: 64,
    }
}

#[derive(Clone, Debug)]
pub struct Definition {
    pub id: String,
    pub version: u32,
    pub role: String,
    pub shape: Schema,
    pub defaults: BTreeMap<String, Value>,
}
impl Definition {
    pub fn new(id: &str, version: u32, role: &str, shape: Schema) -> LangResult<Self> {
        if !valid_key(id) || version == 0 || !valid_key(role) {
            return Err("invalid schema identity".into());
        }
        Ok(Self {
            id: id.into(),
            version,
            role: role.into(),
            shape,
            defaults: BTreeMap::new(),
        })
    }
    pub fn with_default(mut self, name: &str, value: Value) -> LangResult<Self> {
        let Schema::Record(fields) = &self.shape else {
            return Err("defaults require a record".into());
        };
        let (_, ty) = fields
            .iter()
            .find(|(n, _)| n == name)
            .ok_or("unknown default field")?;
        wire::table_bytes(&Schema::U32, ty, &[(json!(0), value.clone())], limits())?;
        self.defaults.insert(name.into(), value);
        Ok(self)
    }
    pub(crate) fn layout(&self) -> LangResult<Layout> {
        let shape = wire::descriptor(&self.shape);
        let schema =
            serde_json::to_vec(&("ink-portable-v1", &self.id, self.version, &self.role, shape))
                .map_err(|e| e.to_string())?;
        Ok(Layout {
            program: Sha256::digest(self.id.as_bytes()).into(),
            schema: Sha256::digest(schema).into(),
            roots: vec![("item".into(), Schema::U32, self.shape.clone())],
            events: vec![],
        })
    }
    pub fn encode(&self, value: Value) -> LangResult<Record> {
        self.encode_with(&self.layout()?, value)
    }
    pub(crate) fn encode_with(&self, layout: &Layout, value: Value) -> LangResult<Record> {
        let data = wire::encode(
            layout,
            &Logical {
                version: 1,
                tables: vec![vec![(json!(0), value)]],
                outbox: vec![],
            },
            limits(),
        )?;
        Ok(Record {
            type_id: self.id.clone(),
            schema: self.version,
            links: BTreeSet::new(),
            data,
        })
    }
    pub fn decode(&self, record: &Record) -> LangResult<Value> {
        self.decode_with(&self.layout()?, record, limits().values)
    }
    pub(crate) fn decode_with(
        &self,
        layout: &Layout,
        record: &Record,
        values: usize,
    ) -> LangResult<Value> {
        if self.id != record.type_id || self.version != record.schema {
            return Err("portable type or version mismatch".into());
        }
        let mut bound = limits();
        // The wire table includes a synthetic key alongside the public value.
        bound.values = bound.values.min(values.saturating_add(1));
        let mut data = wire::decode(layout, &record.data, bound)?;
        if data.version != 1
            || !data.outbox.is_empty()
            || data.tables.len() != 1
            || data.tables[0].len() != 1
            || data.tables[0][0].0 != json!(0)
        {
            return Err("expected exactly one portable value".into());
        }
        Ok(data.tables.pop().unwrap().pop().unwrap().1)
    }
}

/// A catalog is assembled by the destination. Loading data never installs code.
#[derive(Default)]
pub struct Catalog {
    definitions: BTreeMap<(String, u32), Definition>,
    migrations: BTreeMap<(String, u32), Migration>,
}
impl Catalog {
    pub fn register(&mut self, definition: Definition) -> LangResult<()> {
        let key = (definition.id.clone(), definition.version);
        if self.definitions.contains_key(&key) {
            return Err("duplicate schema identity".into());
        }
        self.definitions.insert(key, definition);
        Ok(())
    }
    pub fn definition(&self, id: &str, version: u32) -> Option<&Definition> {
        self.definitions.get(&(id.to_owned(), version))
    }
    /// Import a checked interface closure from one package release. Repeat
    /// with older releases to make earlier schemas available for upgrades.
    pub fn import(&mut self, interfaces: &BTreeMap<String, Interface>) -> LangResult<()> {
        let symbols = interfaces
            .values()
            .flat_map(|i| i.exports.values())
            .map(|s| (s.id.as_str(), s))
            .collect::<BTreeMap<_, _>>();
        let mut added = BTreeMap::new();
        for (id, symbol) in &symbols {
            let Some(schema) = &symbol.schema else {
                continue;
            };
            let mut builder = ShapeBuilder {
                symbols: &symbols,
                stack: vec![],
                remaining: 32_768,
            };
            let shape = builder.named(id, 0)?;
            let d = Definition::new(id, schema.version, &schema.role, shape)?;
            let key = (d.id.clone(), d.version);
            if let Some(old) = self.definitions.get(&key) {
                if old.shape != d.shape || old.role != d.role {
                    return Err(format!("changed {id} without a new schema version"));
                }
            } else {
                added.insert(key, d);
            }
        }
        self.definitions.extend(added);
        Ok(())
    }
}

struct ShapeBuilder<'a> {
    symbols: &'a BTreeMap<&'a str, &'a Symbol>,
    stack: Vec<String>,
    remaining: usize,
}
impl ShapeBuilder<'_> {
    fn charge(&mut self, depth: usize) -> LangResult<()> {
        if depth > 48 || self.remaining == 0 {
            return Err("portable schema expansion limit".into());
        }
        self.remaining -= 1;
        Ok(())
    }
    fn named(&mut self, id: &str, depth: usize) -> LangResult<Schema> {
        self.charge(depth)?;
        if self.stack.iter().any(|n| n == id) {
            return Ok(Schema::Ref(id.into()));
        }
        let s = *self
            .symbols
            .get(id)
            .ok_or_else(|| format!("unavailable named schema {id}"))?;
        self.stack.push(id.into());
        let body = match s.kind.as_str() {
            "record" => Schema::Record(
                s.fields
                    .iter()
                    .map(|(k, t)| Ok((k.clone(), self.ty(t, depth + 1)?)))
                    .collect::<LangResult<_>>()?,
            ),
            "enum" => Schema::Enum(s.variants.clone()),
            "id" => Schema::Id,
            "event" | "state" => {
                self.ty(s.result.as_ref().ok_or("missing payload type")?, depth + 1)?
            }
            _ => return Err(format!("unsupported portable schema {id}")),
        };
        self.stack.pop();
        fn refers(s: &Schema, id: &str) -> bool {
            match s {
                Schema::Ref(n) => n == id,
                Schema::Record(fields) => fields.iter().any(|(_, x)| refers(x, id)),
                Schema::List(x) | Schema::Option(x) | Schema::Vector(x, _) | Schema::Bind(_, x) => {
                    refers(x, id)
                }
                Schema::Result(a, b) => refers(a, id) || refers(b, id),
                _ => false,
            }
        }
        Ok(if refers(&body, id) {
            Schema::Bind(id.into(), Box::new(body))
        } else {
            body
        })
    }
    fn ty(&mut self, ty: &Type, d: usize) -> LangResult<Schema> {
        self.charge(d)?;
        Ok(match ty {
            Type::U32 => Schema::U32,
            Type::U64 => Schema::U64,
            Type::I32 => Schema::I32,
            Type::F32 => Schema::F32,
            Type::F64 => Schema::F64,
            Type::Bool => Schema::Bool,
            Type::Unit => Schema::Unit,
            Type::String => Schema::String,
            Type::Int => Schema::Int,
            Type::Vector(x, n) => Schema::Vector(Box::new(self.ty(x, d + 1)?), *n),
            Type::Option(x) => Schema::Option(Box::new(self.ty(x, d + 1)?)),
            Type::List(x) => Schema::List(Box::new(self.ty(x, d + 1)?)),
            Type::Result(x, y) => {
                Schema::Result(Box::new(self.ty(x, d + 1)?), Box::new(self.ty(y, d + 1)?))
            }
            Type::Named(name) => self.named(name, d + 1)?,
            _ => return Err("export an immutable value for portable data".into()),
        })
    }
}
