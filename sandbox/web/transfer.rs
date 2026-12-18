//! Signed transfers in an execution worker. The host supplies trusted
//! interface sets, policy and converters. Data names no implementation.
#[path = "../../src/portable/converter.rs"]
mod converter;
use super::{delivery, *};
use crate::{
    package_registry::data,
    portable::{Admission as Destination, Catalog, Migration},
};
use std::collections::BTreeSet;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Config {
    data_policy: data::Policy,
    targets: BTreeMap<String, u32>,
    required: BTreeSet<String>,
    preserve_unknown: bool,
    step_budget: usize,
    #[serde(default)]
    add_fields: Vec<(String, u32)>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Binding {
    type_id: String,
    from: u32,
    bytes: usize,
    policy: Policy,
}

pub(super) struct Prepared {
    policy: Destination,
    profile: data::Profile,
    schemas: Catalog,
    converters: Vec<delivery::Binding>,
}

impl Host {
    pub(super) fn open_transfer(
        &mut self,
        now: u64,
        config: Config,
        interfaces: Vec<usize>,
        bindings: Vec<Binding>,
        mut payload: &[u8],
        mut api: &[u8],
    ) -> Result<Reply> {
        if self.registry.trust.is_none() {
            return Err("transfers require a signed catalog".into());
        }
        if !(1..=4).contains(&bindings.len())
            || payload.len() > 16 << 20
            || !(1..=16).contains(&interfaces.len())
            || api.len() > 8 << 20
            || config.targets.len() > 1024
            || config.required.len() > 1024
            || config.add_fields.len() > 256
            || !(1..=256).contains(&config.step_budget)
        {
            return Err("web transfer configuration limit".into());
        }
        let mut schemas = Catalog::default();
        for size in interfaces {
            let (release, rest) = api
                .split_at_checked(size)
                .ok_or("incomplete transfer interface")?;
            api = rest;
            data::import_interfaces(&mut schemas, release)?;
        }
        if !api.is_empty() {
            return Err("trailing transfer interface data".into());
        }
        let profile = data::Profile::new(config.data_policy, &schemas)?;
        let policy = Destination {
            targets: config.targets,
            required: config.required,
            preserve_unknown: config.preserve_unknown,
            step_budget: config.step_budget,
        };
        if policy
            .targets
            .iter()
            .any(|(id, v)| schemas.definition(id, *v).is_none())
            || policy
                .required
                .iter()
                .any(|id| !policy.targets.contains_key(id))
        {
            return Err("missing transfer destination schema".into());
        }
        let mut edges = BTreeSet::new();
        for (id, v) in config.add_fields {
            schemas.migrate_with(&id, v, Migration::AddFields)?;
            edges.insert((id, v));
        }
        let mut memory = 128u64 << 20;
        let mut checked = vec![];
        for binding in bindings {
            let Binding {
                type_id,
                from,
                bytes,
                policy: grant,
            } = binding;
            let to = from.checked_add(1).ok_or("transfer schema overflow")?;
            if !edges.insert((type_id.clone(), from))
                || schemas.definition(&type_id, from).is_none()
                || schemas.definition(&type_id, to).is_none()
                || !policy.targets.get(&type_id).is_some_and(|&v| v >= to)
            {
                return Err("missing schema or duplicate transfer edge".into());
            }
            let entry = converter::pure_entry(&grant)?;
            let (archive, rest) = payload
                .split_at_checked(bytes)
                .ok_or("incomplete transfer source")?;
            payload = rest;
            self.check_slot(archive, &grant.limits)?;
            let release = self
                .registry
                .current(now)?
                .ok_or("missing signed converter")?
                .verify_package(archive, &grant.package_sha256)?;
            memory = memory
                .checked_sub(u64::from(grant.limits.memory_bytes))
                .ok_or("aggregate transfer memory exceeds profile")?;
            checked.push((type_id, from, entry, archive, grant, release));
        }
        if !payload.is_empty() {
            return Err("trailing converter bytes".into());
        }
        // Compile only once all releases, schemas and grants passed admission.
        let mut converters = vec![];
        for (id, from, entry, archive, grant, receipt) in checked {
            let pin = grant.package_sha256.clone();
            let session = Box::new(Session::new(archive, grant)?);
            converter::check_converter(session.report(), &entry, &pin)?;
            converters.push(delivery::Binding {
                type_id: id.clone(),
                from,
                entry: entry.clone(),
                package_sha256: pin,
                receipt,
            });
            schemas.migrate_with(&id, from, Migration::Ink { session, entry })?;
        }
        let reply = encoded(json!({"converters":converters.len(),"guest_sha256":guest_digest()}))?;
        self.registry.digests = converters
            .iter()
            .map(|b| b.receipt.release.sha256.clone())
            .collect();
        self.transfer = Some(Prepared {
            policy,
            profile,
            schemas,
            converters,
        });
        Ok(reply)
    }

    pub(super) fn transfer(
        &mut self,
        now: u64,
        pin: String,
        roots: Vec<String>,
        pack: &[u8],
        previous: &[u8],
        preflight: bool,
    ) -> Result<Reply> {
        let catalog = self
            .registry
            .current(now)?
            .ok_or("transfers require a signed catalog")?;
        let session = self
            .transfer
            .as_mut()
            .ok_or("open a transfer worker first")?;
        let staged =
            delivery::Import::open(catalog, &session.profile, pack, &pin, &roots, previous)?;
        for b in &mut session.converters {
            b.receipt = catalog.pinned_receipt(&b.receipt.release.sha256)?;
        }
        if preflight {
            let plan = session
                .schemas
                .preflight(&staged.source.document, &session.policy)?;
            return staged.preflight(&session.converters, Some(&plan));
        }
        let (next, plan) = session
            .schemas
            .upgrade(&staged.source.document, &session.policy)?;
        staged.finish(&next, &session.converters, Some((&session.schemas, &plan)))
    }
}
