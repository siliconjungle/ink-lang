//! Author-time checking from separately compiled public API files. The result
//! is data only. None of these types can create a Session or grant authority.
use super::*;
use crate::packages::{Interface, Symbol};

#[derive(Clone, Debug, Serialize)]
pub struct Preflight {
    pub format: u32,
    pub interface_sha256: String,
    pub order: Vec<String>,
    pub stages: BTreeMap<String, StageInterface>,
    pub inputs: BTreeMap<String, Port>,
    pub outputs: BTreeSet<String>,
    pub declared_effects: BTreeMap<String, Access>,
}

// A closure is resolved independently for each stage. The same package name
// may refer to different implementations elsewhere in a plan. Check every
// imported API digest and require a single definition per owner inside a unit.
struct Closure<'a> {
    apis: BTreeMap<String, String>,
    types: BTreeMap<&'a str, &'a Symbol>,
}
impl<'a> Closure<'a> {
    fn resolve(root: &'a Interface, known: &BTreeMap<&str, &'a Interface>) -> Result<Self> {
        let mut apis = BTreeMap::new();
        let mut types = BTreeMap::new();
        let mut pending = vec![root];
        while let Some(api) = pending.pop() {
            if let Some(old) = apis.get(&api.name) {
                if old != &api.api_sha256 {
                    return Err(format!("inconsistent API versions for {}", api.name));
                }
                continue;
            }
            if apis.len() >= 129 {
                return Err("interface dependency limit".into());
            }
            apis.insert(api.name.clone(), api.api_sha256.clone());
            for (name, hash) in &api.imports {
                let dependency = known
                    .get(hash.as_str())
                    .filter(|i| i.name == *name)
                    .ok_or_else(|| {
                        format!("missing or incompatible imported API {name} at {hash}")
                    })?;
                pending.push(*dependency);
            }
            for symbol in api.exports.values() {
                if matches!(symbol.kind.as_str(), "record" | "enum" | "id") {
                    types.insert(symbol.id.as_str(), symbol);
                }
            }
        }
        Ok(Self { apis, types })
    }
    fn stage(&self, node: &Stage, api: &Interface) -> Result<StageInterface> {
        let entry = api
            .exports
            .get(&node.entry)
            .filter(|s| matches!(s.kind.as_str(), "fn" | "change" | "query"))
            .ok_or_else(|| format!("private, missing or non-callable export {}", node.entry))?;
        let result = entry
            .result
            .as_ref()
            .ok_or("missing interface return type")?;
        let mut pending = vec![result];
        pending.extend(entry.params.iter().map(|(_, t)| t));
        let mut visited = BTreeSet::new();
        while let Some(t) = pending.pop() {
            match t {
                Type::Named(id) if !id.starts_with("std:") && visited.insert(id) => {
                    let symbol = self
                        .types
                        .get(id.as_str())
                        .ok_or_else(|| format!("unknown public type {id}"))?;
                    pending.extend(symbol.fields.iter().map(|(_, t)| t));
                }
                Type::List(t) | Type::Vector(t, _) | Type::Option(t) => pending.push(t),
                Type::Result(a, b) => pending.extend([a.as_ref(), b.as_ref()]),
                Type::Unknown | Type::Buffer(..) | Type::Table(..) | Type::Map(..) => {
                    return Err("entry requires a transferable value signature".into())
                }
                _ => {}
            }
        }
        Ok(StageInterface {
            package: api.name.clone(),
            api_sha256: api.api_sha256.clone(),
            entry: node.entry.clone(),
            kind: entry.kind.clone(),
            requires: Rights {
                reads: entry.reads.clone(),
                writes: entry.writes.clone(),
                emits: entry.emits.clone(),
            },
            arguments: node.arguments.clone(),
            params: entry
                .params
                .iter()
                .map(|(name, t)| Ok((name.clone(), Port::checked(t.clone(), &self.apis)?)))
                .collect::<Result<_>>()?,
            result: Port::checked(result.clone(), &self.apis)?,
        })
    }
}

impl Plan {
    /// Preview types and public effects without reading source or admitting
    /// code. A matching pin cannot replace archive or authorization checks.
    pub fn preflight(
        &self,
        bindings: &BTreeMap<String, Interface>,
        dependencies: &[Interface],
    ) -> Result<Preflight> {
        let order = self.order(bindings, 32)?;
        if dependencies.len() > 128 {
            return Err("too many imported interfaces".into());
        }
        let mut known = BTreeMap::new();
        for api in bindings.values().chain(dependencies) {
            api.validate_metadata()?;
            known.insert(api.api_sha256.as_str(), api);
        }
        let mut stages = BTreeMap::new();
        let mut used = BTreeSet::new();
        for node in &self.stages {
            let api = bindings.get(&node.id).ok_or("missing interface")?;
            let closure = Closure::resolve(api, &known).map_err(|e| format!("{}: {e}", node.id))?;
            let stage = closure
                .stage(node, api)
                .map_err(|e| format!("{}: {e}", node.id))?;
            used.extend(closure.apis.into_values());
            stages.insert(node.id.clone(), stage);
        }
        if let Some(unused) = dependencies.iter().find(|i| !used.contains(&i.api_sha256)) {
            return Err(format!("unreferenced dependency interface {}", unused.name));
        }
        let outputs = self.outputs.iter().cloned().collect();
        let contract =
            link::Contract::check(&order, &outputs, self.interface_sha256.as_deref(), |id| {
                stages.get(id)
            })?;
        Ok(Preflight {
            format: 1,
            interface_sha256: contract.interface_sha256,
            order,
            stages,
            inputs: contract.inputs,
            outputs,
            declared_effects: contract.effects,
        })
    }
}
