use super::*;
use crate::packages::digest;

impl Budget {
    pub(super) fn reserve(&self, members: &BTreeMap<String, Member<'_>>) -> Result<Self> {
        let mut total = Self {
            stages: members.len() as u32,
            archive_bytes: 0,
            memory_bytes: 0,
            compile_fuel: 0,
            call_fuel: 0,
            compile_allocation: 0,
            call_allocation: 0,
            transfer_bytes: 0,
            events: 0,
        };
        // At most 32 stages. Fuel caps are u64, so still check every addition.
        macro_rules! add {
            ($name:ident,$value:expr) => {
                total.$name = total
                    .$name
                    .checked_add($value)
                    .filter(|n| *n <= self.$name)
                    .ok_or(concat!("composition exceeds aggregate ", stringify!($name)))?;
            };
        }
        for (id, member) in members {
            let l = &member.policy.limits;
            l.validate().map_err(|e| format!("{id}: {e}"))?;
            if member.archive.len() > l.archive_bytes as usize {
                return Err(format!("{id}: archive exceeds sandbox limit"));
            }
            add!(archive_bytes, member.archive.len() as u64);
            add!(memory_bytes, u64::from(l.memory_bytes));
            add!(compile_fuel, l.compile_fuel);
            add!(compile_allocation, u64::from(l.compile_allocation));
            // A rejected transaction may require reloading the last accepted
            // checkpoint before making the next call. Reserve both operations.
            for _ in 0..2 {
                add!(call_fuel, l.call_fuel);
                add!(call_allocation, u64::from(l.call_allocation));
                add!(transfer_bytes, u64::from(l.state_bytes));
            }
            add!(
                transfer_bytes,
                u64::from(l.argument_bytes)
                    + u64::from(l.result_bytes)
                    + u64::from(l.pending_bytes)
            );
            add!(events, u64::from(l.events_per_call));
        }
        Ok(total)
    }
}

fn name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value.bytes().enumerate().all(|(i, b)| {
            b.is_ascii_alphabetic() || b == b'_' || (i != 0 && (b.is_ascii_digit() || b == b'-'))
        })
}

impl Plan {
    pub(super) fn order<T>(
        &self,
        members: &BTreeMap<String, T>,
        limit: u32,
    ) -> Result<Vec<String>> {
        if self.format != 1
            || self.stages.is_empty()
            || self.stages.len() > 32
            || self.stages.len() > limit as usize
            || self.stages.len() != members.len()
        {
            return Err("invalid composition format, member count or stage limit".into());
        }
        let mut remaining = BTreeMap::new();
        for node in &self.stages {
            if !name(&node.id)
                || !name(&node.entry)
                || !members.contains_key(&node.id)
                || node.arguments.len() > 128
                || remaining.insert(node.id.clone(), node).is_some()
            {
                return Err(format!("invalid, duplicate or unbound stage {}", node.id));
            }
            for arg in &node.arguments {
                match arg {
                    Source::From(from) if !members.contains_key(from) => {
                        return Err(format!("{}: unknown source stage {from}", node.id))
                    }
                    Source::Input(input) if !name(input) => {
                        return Err(format!("{}: invalid host input name", node.id))
                    }
                    _ => {}
                }
            }
        }
        if self.outputs.len() > members.len()
            || self.outputs.iter().any(|id| !members.contains_key(id))
            || self.outputs.iter().collect::<BTreeSet<_>>().len() != self.outputs.len()
        {
            return Err("unknown or duplicate composition output".into());
        }
        let mut order = Vec::new();
        // Ready ties are ordered by the host's stage ID, independent of file order.
        while !remaining.is_empty() {
            let next = remaining
                .iter()
                .find(|(_, node)| {
                    node.arguments.iter().all(|arg| match arg {
                        Source::Input(_) => true,
                        Source::From(stage) => !remaining.contains_key(stage),
                    })
                })
                .map(|(id, _)| id.clone())
                .ok_or_else(|| {
                    format!(
                        "composition cycle among {:?}",
                        remaining.keys().collect::<Vec<_>>()
                    )
                })?;
            remaining.remove(&next);
            order.push(next);
        }
        Ok(order)
    }
}

impl Port {
    pub(super) fn checked(ty: Type, apis: &BTreeMap<String, String>) -> Result<Self> {
        let mut owners = BTreeMap::new();
        let mut pending = vec![&ty];
        while let Some(t) = pending.pop() {
            match t {
                Type::U32
                | Type::U64
                | Type::I32
                | Type::Int
                | Type::Bool
                | Type::Unit
                | Type::String
                | Type::F32
                | Type::F64 => {}
                Type::Vector(t, _) | Type::List(t) | Type::Option(t) => pending.push(t),
                Type::Result(a, b) => pending.extend([a.as_ref(), b.as_ref()]),
                Type::Named(n) if n.starts_with("std:") => {} // one pinned guest and standard library
                Type::Named(n) => {
                    let (owner, _) = n
                        .strip_prefix("ink:")
                        .and_then(|n| n.split_once('/'))
                        .ok_or("unresolved nominal type")?;
                    let api = apis.get(owner).ok_or("missing nominal type owner")?;
                    owners.insert(owner.to_owned(), api.clone());
                }
                Type::Unknown | Type::Table(..) | Type::Buffer(..) | Type::Map(..) => {
                    return Err("composition requires a transferable value type".into())
                }
            }
        }
        Ok(Self { ty, owners })
    }
}

fn open(node: Stage, member: Member<'_>) -> Result<(Session, CheckedStage)> {
    let Member {
        archive,
        mut policy,
    } = member;
    // Never parse the archive or accept type metadata outside the metered guest.
    let (machine, (report, mut boundary), usage) =
        admit::<(Report, Boundary)>(archive, &policy.limits, "prepare_link")?;
    policy.entries.retain(|name, _| name == &node.entry);
    let session = Session::from_admission(archive, policy, machine, report, usage)?;
    let declaration = session.authorized(&node.entry)?;
    let signature = boundary
        .calls
        .remove(&node.entry)
        .ok_or("entry requires a transferable value signature")?;
    if signature.params.len() != node.arguments.len() {
        return Err(format!(
            "{} expects {} arguments",
            node.entry,
            signature.params.len()
        ));
    }
    let api_sha256 = boundary
        .apis
        .get(&session.report.name)
        .ok_or("missing public interface")?
        .clone();
    let interface = StageInterface {
        package: session.report.name.clone(),
        api_sha256,
        entry: node.entry,
        kind: declaration.kind.clone(),
        requires: declaration.requires.clone(),
        arguments: node.arguments,
        params: signature
            .params
            .into_iter()
            .map(|(n, t)| Ok((n, Port::checked(t, &boundary.apis)?)))
            .collect::<Result<_>>()?,
        result: Port::checked(signature.result, &boundary.apis)?,
    };
    let info = CheckedStage {
        package_sha256: session.report.package_sha256.clone(),
        program_sha256: session.report.program_sha256.clone(),
        policy_sha256: digest(&session.policy)?,
        interface,
    };
    Ok((session, info))
}

impl Composition {
    pub fn link(plan: Plan, members: BTreeMap<String, Member<'_>>, budget: Budget) -> Result<Self> {
        let order = plan.order(&members, budget.stages)?;
        let reservation = budget.reserve(&members)?;
        let mut sessions = BTreeMap::new();
        let mut stages = BTreeMap::<String, CheckedStage>::new();
        let outputs = plan.outputs.into_iter().collect::<BTreeSet<_>>();
        let mut members = members;
        let mut nodes = plan
            .stages
            .into_iter()
            .map(|node| (node.id.clone(), node))
            .collect::<BTreeMap<_, _>>();
        for id in &order {
            let node = nodes.remove(id).ok_or("missing stage")?;
            let member = members.remove(id).ok_or("missing host binding")?;
            let (session, stage) = open(node, member).map_err(|e| format!("{id}: {e}"))?;
            stages.insert(id.clone(), stage);
            sessions.insert(id.clone(), session);
        }
        let contract = Contract::check(&order, &outputs, plan.interface_sha256.as_deref(), |id| {
            stages.get(id).map(|s| &s.interface)
        })?;
        // Policy and guest revisions must be reauthorized, but do not by
        // themselves alter the identity of an existing state graph.
        let identity = stages
            .iter()
            .map(|(id, s)| {
                (
                    id,
                    &s.package_sha256,
                    &s.program_sha256,
                    &s.entry,
                    &s.arguments,
                )
            })
            .collect::<Vec<_>>();
        let plan_sha256 = digest(&(1, &order, &identity, &outputs))?;
        let description = Description {
            format: 1,
            plan_sha256,
            interface_sha256: contract.interface_sha256,
            guest_sha256: guest_digest(),
            order,
            stages,
            inputs: contract.inputs,
            outputs,
            reservation,
            effects: contract.effects,
        };
        Ok(Self {
            description,
            members: sessions,
            ticket: 0,
            pending: None,
        })
    }

    pub fn description(&self) -> &Description {
        &self.description
    }
}

pub(super) struct Contract {
    pub interface_sha256: String,
    pub inputs: BTreeMap<String, Port>,
    pub effects: BTreeMap<String, Access>,
}
impl Contract {
    /// The same edge and identity rules apply to a source-free preview and to
    /// freshly verified source. Never turn the preview itself into a session.
    pub(super) fn check<'a>(
        order: &[String],
        outputs: &BTreeSet<String>,
        expected: Option<&str>,
        lookup: impl Fn(&str) -> Option<&'a StageInterface>,
    ) -> Result<Self> {
        let mut inputs = BTreeMap::<String, Port>::new();
        let mut effects = BTreeMap::<String, Access>::new();
        let mut bindings = Vec::with_capacity(order.len());
        for id in order {
            let stage = lookup(id).ok_or("missing public stage")?;
            if stage.arguments.len() != stage.params.len() {
                return Err(format!(
                    "{id}.{} expects {} arguments",
                    stage.entry,
                    stage.params.len()
                ));
            }
            for (arg, (param, want)) in stage.arguments.iter().zip(&stage.params) {
                let (source, actual) = match arg {
                    Source::From(other) => (
                        other,
                        &lookup(other).ok_or("missing checked predecessor")?.result,
                    ),
                    Source::Input(key) => (
                        key,
                        &*inputs.entry(key.clone()).or_insert_with(|| want.clone()),
                    ),
                };
                if actual != want {
                    return Err(format!("{id}.{} parameter {param}: type or public API mismatch from {source}, expected {want:?}, got {actual:?}",stage.entry));
                }
            }
            for key in &stage.requires.reads {
                effects
                    .entry(key.clone())
                    .or_default()
                    .readers
                    .insert(id.clone());
            }
            for key in &stage.requires.writes {
                effects
                    .entry(key.clone())
                    .or_default()
                    .writers
                    .insert(id.clone());
            }
            for key in &stage.requires.emits {
                effects
                    .entry(key.clone())
                    .or_default()
                    .emitters
                    .insert(id.clone());
            }
            // The API digest already includes signatures, public effects,
            // private-effect markers and imported API digests. The real
            // policy and archive pins remain independent host requirements.
            bindings.push((
                id,
                &stage.package,
                &stage.api_sha256,
                &stage.entry,
                &stage.arguments,
            ));
        }
        let interface_sha256 = digest(&(1, bindings, outputs))?;
        if expected.is_some_and(|pin| pin != interface_sha256) {
            return Err("composition interface pin changed, review the plan again".into());
        }
        Ok(Self {
            interface_sha256,
            inputs,
            effects,
        })
    }
}
