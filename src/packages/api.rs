//! Interfaces are independent of paths, private bodies and linker spellings.
//! Recompute them on admission. A claimed signature never replaces checking.
use super::*;
use ink_core::{
    action_ir::CheckedActions,
    core::{CheckedModule, Type},
    effects::CheckedEffects,
};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Symbol {
    pub kind: String,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<Schema>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<(String, Type)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Type>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<(String, Type)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variants: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub reads: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub writes: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub emits: BTreeSet<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Interface {
    pub format: u32,
    pub name: String,
    pub version: Version,
    pub source_sha256: String,
    pub api_sha256: String,
    #[serde(deserialize_with = "unique")]
    pub exports: BTreeMap<String, Symbol>,
    /// API identities, not whole implementation digests.
    #[serde(deserialize_with = "unique")]
    pub imports: BTreeMap<String, String>,
}

fn public_type(t: &mut Type, names: &BTreeMap<String, String>) -> LangResult<()> {
    match t {
        Type::Named(n) => {
            *n = names
                .get(n)
                .ok_or_else(|| format!("public signature leaks private or unsupported type {n}"))?
                .clone()
        }
        Type::List(x) | Type::Option(x) | Type::Vector(x, _) | Type::Buffer(x) => {
            public_type(x, names)?
        }
        Type::Result(x, y) | Type::Map(x, y) | Type::Table(x, y) => {
            public_type(x, names)?;
            public_type(y, names)?;
        }
        Type::Unknown => return Err("incomplete public type".into()),
        _ => {}
    }
    Ok(())
}

pub(super) fn compile(
    a: &Archive,
    m: &Manifest,
    loaded: &Loaded,
    interfaces: &BTreeMap<String, Interface>,
) -> LangResult<Interface> {
    let checked = CheckedModule::from_source(loaded.program.clone())?;
    let p = checked.program();
    let effects = if p.actions.is_empty() {
        None
    } else {
        Some(CheckedEffects::derive(
            &CheckedActions::elaborate_with_frozen_roots(&checked)?,
        )?)
    };
    let mut public = BTreeMap::new();
    let mut ids = BTreeSet::new();
    for file in &loaded.files {
        if let Some(std) = file.path.to_str().filter(|n| n.starts_with("std:")) {
            for d in &file.declarations {
                public.insert(d.linked.clone(), format!("{std}/{}", d.name));
            }
        } else {
            let (owner, path) = components(&file.path)?;
            let manifest = &a.unit(owner)?.manifest;
            if path != manifest.entry {
                continue;
            }
            let allowed = manifest.exports.iter().collect::<BTreeSet<_>>();
            for d in &file.declarations {
                if allowed.contains(&d.name) {
                    let id = manifest.type_id(&d.name);
                    if !ids.insert(id.clone()) {
                        return Err(format!("duplicate or ambiguous public ID {id}"));
                    }
                    public.insert(d.linked.clone(), id);
                }
            }
        }
    }
    let declarations = loaded.files[0]
        .declarations
        .iter()
        .map(|d| (d.name.as_str(), d.kind.as_str()))
        .collect::<BTreeMap<_, _>>();
    let mut exports = BTreeMap::new();
    for name in &m.exports {
        let Some(kind) = declarations.get(name.as_str()).copied() else {
            return Err(format!("{}: no declaration for export {name}", m.name));
        };
        let missing = || format!("{}: {name} needs a concrete, checked interface", m.name);
        let mut s = Symbol {
            kind: kind.into(),
            id: m.type_id(name),
            schema: m.schemas.get(name).cloned(),
            params: vec![],
            result: None,
            fields: vec![],
            variants: vec![],
            reads: BTreeSet::new(),
            writes: BTreeSet::new(),
            emits: BTreeSet::new(),
        };
        match kind {
            "fn" => {
                let f = p
                    .functions
                    .iter()
                    .find(|f| &f.name == name)
                    .ok_or_else(missing)?;
                s.params = f.params.clone();
                s.result = Some(f.result.clone());
            }
            "query" | "change" => {
                let f = p
                    .actions
                    .iter()
                    .find(|f| &f.name == name)
                    .ok_or_else(missing)?;
                s.params = f.params.clone();
                s.result = Some(f.result.clone());
                let access = &effects
                    .as_ref()
                    .and_then(|e| e.action(name))
                    .ok_or_else(missing)?
                    .access;
                // Preserve the existence of internal effects without leaking private names.
                let visible =
                    |n: &String| public.get(n).cloned().unwrap_or_else(|| "@internal".into());
                s.reads = access.reads.iter().map(visible).collect();
                s.writes = access.writes.iter().map(visible).collect();
                s.emits = access.emits.iter().map(visible).collect();
            }
            "record" => s.fields = p.records.get(name).ok_or_else(missing)?.clone(),
            "enum" => s.variants = p.enums.get(name).ok_or_else(missing)?.clone(),
            "id" if p.ids.contains(name) => {}
            "event" => s.result = Some(p.events.get(name).ok_or_else(missing)?.clone()),
            "state" | "keep" => {
                if p.contracts.private_states.contains(name) {
                    return Err(format!("cannot export private state {name}"));
                }
                let binding = p
                    .states
                    .iter()
                    .chain(&p.keeps)
                    .find(|f| &f.name == name)
                    .ok_or_else(missing)?;
                s.result = Some(match &binding.ty {
                    Type::Table(key, value)
                        if **key == Type::U32 && loaded.value_states.contains(name) =>
                    {
                        (**value).clone()
                    }
                    ty => ty.clone(),
                });
            }
            _ => return Err(missing()),
        }
        if s.schema.is_some() && !matches!(kind, "id" | "record" | "enum" | "event" | "state") {
            return Err(format!("{name} cannot declare a state schema"));
        }
        for (_, t) in s.fields.iter_mut().chain(&mut s.params) {
            public_type(t, &public)?;
        }
        if let Some(t) = &mut s.result {
            public_type(t, &public)?;
        }
        exports.insert(name.clone(), s);
    }
    let imports = m
        .dependencies
        .values()
        .map(|r| {
            let interface = interfaces
                .get(&r.name)
                .ok_or("dependency has no checked interface")?;
            Ok((r.name.clone(), interface.api_sha256.clone()))
        })
        .collect::<LangResult<BTreeMap<_, _>>>()?;
    // Bind the public description of imported nominal types as well.
    let api_sha256 = digest(&(FORMAT, &m.name, &exports, &imports))?;
    Ok(Interface {
        format: FORMAT,
        name: m.name.clone(),
        version: m.version.clone(),
        source_sha256: a.unit(&m.name)?.pin()?.sha256,
        api_sha256,
        exports,
        imports,
    })
}

#[derive(Debug, Serialize)]
pub struct Compatibility {
    pub compatible: bool,
    pub breaking: Vec<String>,
    pub added: Vec<String>,
}
pub fn compare(old: &Interface, new: &Interface) -> LangResult<Compatibility> {
    for i in [old, new] {
        if i.format != FORMAT || digest(&(FORMAT, &i.name, &i.exports, &i.imports))? != i.api_sha256
        {
            return Err("interface format or digest mismatch".into());
        }
    }
    let mut breaking = Vec::new();
    if old.name != new.name {
        breaking.push("package name changed".into());
    }
    for (key, s) in &old.exports {
        match new.exports.get(key) {
            None => breaking.push(format!("removed {key}")),
            Some(next) if s != next => breaking.push(format!("changed {key}")),
            _ => {}
        }
    }
    for (name, digest) in &old.imports {
        if new.imports.get(name) != Some(digest) {
            breaking.push(format!("changed imported API {name} (review required)"));
        }
    }
    let added = new
        .exports
        .keys()
        .filter(|k| !old.exports.contains_key(*k))
        .cloned()
        .collect();
    Ok(Compatibility {
        compatible: breaking.is_empty(),
        breaking,
        added,
    })
}
