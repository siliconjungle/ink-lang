use super::*;
use crate::sandbox::Session;

/// Checked additive updates or an explicitly admitted, pure Ink entry.
pub enum Migration {
    AddFields,
    Ink {
        session: Box<Session>,
        entry: String,
    },
}
/// Only the destination selects active types. Missing optional data can be
/// retained as opaque bytes; it cannot select its own migrator.
#[derive(Clone, Debug)]
pub struct Admission {
    pub targets: BTreeMap<String, u32>,
    pub required: BTreeSet<String>,
    pub preserve_unknown: bool,
    pub step_budget: usize,
}
impl Default for Admission {
    fn default() -> Self {
        Self {
            targets: BTreeMap::new(),
            required: BTreeSet::new(),
            preserve_unknown: true,
            step_budget: 1024,
        }
    }
}
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Ready,
    Preserve,
    Upgrade { from: u32, to: u32 },
    Block(String),
}
#[derive(Clone, Debug, Serialize)]
pub struct Plan {
    pub decisions: BTreeMap<String, Decision>,
    pub blocked: Vec<String>,
    pub steps: usize,
}
impl Plan {
    pub fn compatible(&self) -> bool {
        self.blocked.is_empty()
    }
}
fn fields(s: &Schema) -> LangResult<&[(String, Schema)]> {
    if let Schema::Record(fields) = s {
        Ok(fields)
    } else {
        Err("automatic migration requires record schemas".into())
    }
}
fn defaults(before: &Definition, after: &Definition) -> LangResult<BTreeMap<String, Value>> {
    let old = fields(&before.shape)?;
    let new = fields(&after.shape)?;
    if before.role != after.role || old.iter().any(|field| !new.contains(field)) {
        return Err("changed role or non-additive field requires a migration function".into());
    }
    let mut result = BTreeMap::new();
    for (name, ty) in new {
        if old.iter().any(|(n, _)| n == name) {
            continue;
        }
        let value = match after.defaults.get(name) {
            Some(value) => value.clone(),
            None if matches!(ty, Schema::Option(_)) => json!({"None":null}),
            None => return Err(format!("missing default for field {name}")),
        };
        result.insert(name.clone(), value);
    }
    Ok(result)
}
impl Catalog {
    /// Each registered edge increments one schema version. No implicit downgrade,
    /// ambiguous path selection or version skipping.
    pub fn migrate_with(&mut self, id: &str, from: u32, method: Migration) -> LangResult<()> {
        let before = self
            .definition(id, from)
            .ok_or("missing source definition")?;
        let after = self
            .definition(id, from.checked_add(1).ok_or("version overflow")?)
            .ok_or("missing destination definition")?;
        match &method {
            Migration::AddFields => {
                defaults(before, after)?;
            }
            Migration::Ink { session, entry } => {
                if session.disabled()
                    || !session
                        .report()
                        .entries
                        .get(entry)
                        .is_some_and(|e| e.kind == "fn")
                {
                    return Err("migration requires an enabled pure Ink entry".into());
                }
            }
        }
        let key = (id.into(), from);
        if self.migrations.contains_key(&key) {
            return Err("duplicate migration".into());
        }
        self.migrations.insert(key, method);
        Ok(())
    }
    pub fn preflight(&self, doc: &Document, destination: &Admission) -> LangResult<Plan> {
        self.plan_with(doc, destination, |edge| match self.migrations.get(edge) {
            Some(Migration::Ink { session, .. }) if session.disabled() => {
                Err("disabled migration session".into())
            }
            Some(_) => Ok(()),
            None => Err(format!("missing migration {} v{}", edge.0, edge.1)),
        })
    }

    pub(super) fn plan_with(
        &self,
        doc: &Document,
        destination: &Admission,
        available: impl Fn(&(String, u32)) -> LangResult<()>,
    ) -> LangResult<Plan> {
        doc.encode()?;
        let mut plan = Plan {
            decisions: BTreeMap::new(),
            blocked: vec![],
            steps: 0,
        };
        for id in &destination.required {
            if !destination
                .targets
                .get(id)
                .is_some_and(|&version| self.definition(id, version).is_some())
            {
                plan.blocked.push(format!("missing required schema {id}"));
            }
        }
        for (key, item) in &doc.entries {
            let id = &item.type_id;
            let decide = || -> LangResult<Decision> {
                let Some(&target) = destination.targets.get(id) else {
                    if destination.preserve_unknown && !destination.required.contains(id) {
                        return Ok(Decision::Preserve);
                    }
                    return Err(format!("unavailable type {id}"));
                };
                let Some(before) = self.definition(id, item.schema) else {
                    if destination.preserve_unknown && !destination.required.contains(id) {
                        return Ok(Decision::Preserve);
                    }
                    return Err(format!("unavailable source schema {id} v{}", item.schema));
                };
                before.decode(item)?;
                if self.definition(id, target).is_none() {
                    return Err(format!("unavailable target {id} v{target}"));
                }
                if item.schema == target {
                    return Ok(Decision::Ready);
                }
                if item.schema > target {
                    return Err("schema downgrade denied".into());
                }
                if target - item.schema > 64 {
                    return Err("migration chain limit".into());
                }
                for version in item.schema..target {
                    available(&(id.clone(), version))?;
                }
                Ok(Decision::Upgrade {
                    from: item.schema,
                    to: target,
                })
            };
            let decision = decide().unwrap_or_else(Decision::Block);
            match &decision {
                Decision::Block(reason) => plan.blocked.push(format!("{key}: {reason}")),
                Decision::Upgrade { from, to } => plan.steps += (*to - *from) as usize,
                _ => {}
            }
            plan.decisions.insert(key.clone(), decision);
        }
        if plan.steps > destination.step_budget {
            plan.blocked.push("migration step budget exceeded".into());
        }
        Ok(plan)
    }

    /// Stage every change in a detached document. Neither the input bytes nor
    /// the store can be touched by a failing or disallowed migration.
    pub fn upgrade(
        &mut self,
        original: &Document,
        destination: &Admission,
    ) -> LangResult<(Document, Plan)> {
        let plan = self.preflight(original, destination)?;
        let next = stage(
            &self.definitions,
            original,
            &plan,
            |edge, before, after, data| match self
                .migrations
                .get_mut(edge)
                .ok_or("lost migration")?
            {
                Migration::AddFields => add_fields(before, after, data),
                Migration::Ink { session, entry } => {
                    Ok(session.invoke(entry, &Value::Array(vec![data]))?.result)
                }
            },
        )?;
        Ok((next, plan))
    }
}

pub(super) fn add_fields(
    before: &Definition,
    after: &Definition,
    mut data: Value,
) -> LangResult<Value> {
    let obj = data.as_object_mut().ok_or("expected record")?;
    obj.extend(defaults(before, after)?);
    Ok(data)
}

// Both the embedded and supervised paths must preserve opaque values, IDs
// and links, and check each intermediate record against the host schema.
pub(super) fn stage(
    definitions: &BTreeMap<(String, u32), Definition>,
    original: &Document,
    plan: &Plan,
    mut apply: impl FnMut(&(String, u32), &Definition, &Definition, Value) -> LangResult<Value>,
) -> LangResult<Document> {
    if !plan.compatible() {
        return Err(plan.blocked.join(", "));
    }
    let mut staged = original.clone();
    let mut size = original.encode()?.len();
    for (key, decision) in &plan.decisions {
        let Decision::Upgrade { from, to } = decision else {
            continue;
        };
        let item = staged.entries.get_mut(key).ok_or("lost staged item")?;
        let id = item.type_id.clone();
        for version in *from..*to {
            let edge = (id.clone(), version);
            let before = &definitions[&edge];
            let after = &definitions[&(id.clone(), version + 1)];
            let payload = apply(&edge, before, after, before.decode(item)?)?;
            let mut next = after.encode(payload)?;
            size = size
                .checked_sub(item.data.len())
                .and_then(|n| n.checked_add(next.data.len()))
                .ok_or("upgrade length overflow")?;
            if size > MAX_DOCUMENT {
                return Err("upgraded document too large".into());
            }
            next.links = std::mem::take(&mut item.links);
            *item = next;
        }
    }
    staged.encode()?;
    Ok(staged)
}
