//! Exact immutable value-policy correspondence across checked modules.
//! A matching schema/name/hash alone establishes no invariant. This initial
//! domain compares actual reachable source declarations and predicates.
use crate::{analysis, contracts, core::{CheckedModule, Expr, Function, Program, Type}, input_demand::Demand, LangResult};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Endpoint {
    pub function: String,
    /// None selects the result; Some selects a parameter.
    pub parameter: Option<usize>,
}

pub struct CheckedLink {
    source: CheckedModule,
    source_endpoint: Endpoint,
    target_bytes: Vec<u8>,
    target_function: String,
    target_parameter: usize,
    source_demand: Demand,
    target_demand: Demand,
}
impl CheckedLink {
    pub fn source(&self) -> &CheckedModule { &self.source }
    pub fn source_endpoint(&self) -> &Endpoint { &self.source_endpoint }
    pub fn target_function(&self) -> &str { &self.target_function }
    pub fn target_parameter(&self) -> usize { self.target_parameter }
    pub fn source_demand(&self) -> &Demand { &self.source_demand }
    pub fn target_demand(&self) -> &Demand { &self.target_demand }
    pub fn require_target(&self, module: &CheckedModule) -> LangResult<()> {
        if module.bytes()? != self.target_bytes { return Err("value interface target source mismatch".into()); }
        Ok(())
    }
}

fn stateless(module: &CheckedModule) -> LangResult<()> {
    let p = module.program();
    if !p.states.is_empty() || !p.keeps.is_empty() || !p.actions.is_empty()
        || !p.events.is_empty() || !p.contracts.learning.is_empty() || !p.contracts.tasks.is_empty() {
        return Err("value interface links require stateless non-learning modules".into());
    }
    if module.bytes()?.len() > 4_000_000 { return Err("value interface source byte budget".into()); }
    Ok(())
}

fn endpoint<'a>(module: &'a CheckedModule, endpoint: &Endpoint) -> LangResult<(&'a Function, &'a Type)> {
    let p = module.program();
    let function = p.functions.iter().find(|f| f.name == endpoint.function).ok_or("value interface function")?;
    if function.params.iter().any(|(_, t)| crate::local_collections::owned(t, p))
        || crate::local_collections::owned(&function.result, p) {
        return Err("value interface excludes owned endpoints".into());
    }
    let ty = if let Some(index) = endpoint.parameter {
        &function.params.get(index).ok_or("value interface parameter")?.1
    } else { &function.result };
    let mut types = vec![ty];
    let mut seen = BTreeSet::new();
    let mut work = 0usize;
    while let Some(ty) = types.pop() {
        work += 1;
        if work > 4096 { return Err("value interface type budget".into()); }
        match ty {
            Type::Table(..) | Type::Buffer(_) | Type::Map(..) | Type::Unknown => return Err("value interface requires immutable public values".into()),
            Type::Named(name) if seen.insert(name) => {
                if let Some(fields) = p.records.get(name) { types.extend(fields.iter().map(|(_,t)|t)); }
            }
            Type::List(t) | Type::Vector(t,_) | Type::Option(t) => types.push(t),
            Type::Result(a,b) => { types.push(a); types.push(b); }
            _ => (),
        }
    }
    Ok((function, ty))
}

#[derive(Serialize)]
struct Closure {
    ty: Type,
    predicates: Vec<Expr>,
    records: BTreeMap<String, Vec<(String, Type)>>,
    enums: BTreeMap<String, Vec<String>>,
    ids: BTreeSet<String>,
    invariants: BTreeMap<String, Expr>,
    functions: BTreeMap<String, Function>,
    preconditions: BTreeMap<String, String>,
}

fn closure(p: &Program, ty: &Type) -> LangResult<Vec<u8>> {
    if p.functions.len() > crate::core::MAX_DECLARATIONS { return Err("value interface source function budget".into()); }
    let index = p.functions.iter().map(|f|(f.name.as_str(), f)).collect::<BTreeMap<_,_>>();
    let predicates = contracts::values::predicates(p, ty, Expr::Var("__ink_link_value".into()))?;
    let mut out = Closure { ty:ty.clone(), predicates:predicates.clone(), records:BTreeMap::new(),
        enums:BTreeMap::new(), ids:BTreeSet::new(), invariants:BTreeMap::new(),
        functions:BTreeMap::new(), preconditions:BTreeMap::new() };
    let mut types = vec![ty.clone()];
    let mut expressions = predicates.into_iter().map(|e|(e,vec!["__ink_link_value".to_string()])).collect::<Vec<_>>();
    let mut functions = vec![];
    let mut seen_types = BTreeSet::new();
    let mut work = p.functions.len();
    // All expression traversal uses the core term visitor. Each queued body is
    // charged before cloning or discovering more declarations.
    loop {
        while let Some(ty) = types.pop() {
            work += 1;
            if work > 65_536 || seen_types.len() > 4096 { return Err("value interface closure work budget".into()); }
            if !seen_types.insert(crate::registry::canonical(&ty)?) { continue; }
            match ty {
                Type::Named(name) => {
                    if let Some(fields) = p.records.get(&name) {
                        work = work.checked_add(fields.len()).ok_or("value interface closure budget")?;
                        if work > 65_536 { return Err("value interface closure work budget".into()); }
                        out.records.insert(name.clone(), fields.clone());
                        types.extend(fields.iter().map(|(_,t)|t.clone()));
                        if let Some(invariant) = p.contracts.value_invariants.get(&name) {
                            out.invariants.insert(name, invariant.clone());
                            expressions.push((invariant.clone(),vec!["value".into()]));
                        }
                    } else if let Some(variants) = p.enums.get(&name) {
                        out.enums.insert(name, variants.clone());
                    } else if p.ids.contains(&name) {
                        out.ids.insert(name);
                    } else { return Err("value interface missing nominal declaration".into()); }
                }
                Type::List(t) | Type::Buffer(t) | Type::Vector(t,_) | Type::Option(t) => types.push(*t),
                Type::Result(a,b) | Type::Map(a,b) | Type::Table(a,b) => { types.push(*a); types.push(*b); }
                Type::Unknown => return Err("value interface unresolved type".into()),
                _ => (),
            }
        }
        while let Some((expression,bound)) = expressions.pop() {
            work += 2*analysis::node_count(&expression, 65_536usize.saturating_sub(work)/2)
                .ok_or("value interface closure work budget")?;
            let mut free=analysis::free_variables(&expression);
            for name in bound {free.remove(&name);}
            analysis::walk(&expression, |node| match node {
                Expr::Call(name,_) if index.contains_key(name.as_str()) => functions.push(name.clone()),
                Expr::Record(name,_) => types.push(Type::Named(name.clone())),
                Expr::Field(base,_) => {
                    if let Expr::Var(name) = base.as_ref() {
                        if free.contains(name)&&p.enums.contains_key(name) { types.push(Type::Named(name.clone())); }
                    }
                }
                Expr::Let(_,Some(ty),_,_) => types.push((**ty).clone()),
                _ => (),
            });
        }
        while let Some(name) = functions.pop() {
            if out.functions.contains_key(&name) { continue; }
            if out.functions.len() >= 128 { return Err("value interface function closure budget".into()); }
            let function = *index.get(name.as_str()).ok_or("value interface helper")?;
            work += analysis::node_count(&function.body, 65_536usize.saturating_sub(work))
                .ok_or("value interface copied-body work budget")?;
            // Bind actual precondition execution as well as the helper body.
            if let Some(guard) = p.contracts.precondition_checks.get(&name) {
                out.preconditions.insert(name.clone(), guard.clone());
                functions.push(guard.clone());
            }
            types.push(function.result.clone());
            types.extend(function.params.iter().map(|(_,t)|t.clone()));
            expressions.push((function.body.clone(),function.params.iter().map(|(n,_)|n.clone()).collect()));
            out.functions.insert(name, function.clone());
        }
        if types.is_empty() && expressions.is_empty() && functions.is_empty() { break; }
    }
    let bytes = crate::registry::canonical(&out)?;
    if bytes.len() > 4_000_000 { return Err("value interface closure byte budget".into()); }
    Ok(bytes)
}

/// Source contracts already authenticate each predicate and helper. This check
/// establishes exact policy correspondence only. Runtime membership must still
/// establish that a particular private captured value satisfied that policy.
/// Different definitions decline; no syntactic similarity or sampled value is a
/// substitute for ordinary equality evidence in a future broader domain.
pub fn check(source: &CheckedModule, from: Endpoint, target: &CheckedModule,
             target_function: &str, target_parameter: usize) -> LangResult<CheckedLink> {
    stateless(source)?; stateless(target)?;
    let (source_function, source_type) = endpoint(source, &from)?;
    let to = Endpoint { function:target_function.into(), parameter:Some(target_parameter) };
    let (target_function_value, target_type) = endpoint(target, &to)?;
    if source_type != target_type || closure(source.program(), source_type)? != closure(target.program(), target_type)? {
        return Err("value interface predicate/type closure mismatch".into());
    }
    let source_demand = from.parameter.map(|i|crate::input_demand::paths(source_function, source.program())[i].clone()).unwrap_or(Demand::All);
    let target_demand = crate::input_demand::paths(target_function_value, target.program())[target_parameter].clone();
    Ok(CheckedLink { source:source.clone(), source_endpoint:from, target_bytes:target.bytes()?,
        target_function:target_function.into(), target_parameter, source_demand, target_demand })
}
