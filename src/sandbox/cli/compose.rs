//! The host specifies every path and data flow. No file name is derived from
//! an archive, stage name, event, checked signature or runtime result.
use super::*;
use composition::{Budget, Composition, Member, Plan};

const USAGE: &str = "ink sandbox compose PLAN --bind ID ARCHIVE POLICY ... [--budget LIMITS] [--input JSON [--state SAVE]] [--trust FILE --cache DIR (--source URL_OR_DIR | --offline)]";
const SAVE_LIMIT: usize = 96 << 20;

pub(super) fn plan(args: &[String]) -> Result<()> {
    const HELP:&str="ink sandbox plan PLAN --api ID FILE.inki ... [--dependency FILE.inki ...] [--pin NEW_PLAN]";
    let (path, mut flags) = args.split_first().ok_or(HELP)?;
    let mut plan: Plan = load(path, 1 << 20)?;
    let (mut bindings, mut deps, mut pin) = (BTreeMap::new(), Vec::new(), None);
    let mut remaining = 32 << 20;
    let mut api = |path: &str| -> Result<crate::packages::Interface> {
        let bytes = read(path, remaining.min(16 << 20))?;
        remaining -= bytes.len();
        serde_json::from_slice(&bytes).map_err(|e| format!("{path}: {e}"))
    };
    while !flags.is_empty() {
        match flags {
            [op, id, path, rest @ ..] if op == "--api" && bindings.len() < 32 => {
                if bindings.insert(id.clone(), api(path)?).is_some() {
                    return Err("duplicate interface binding".into());
                }
                flags = rest;
            }
            [op, path, rest @ ..] if op == "--dependency" && deps.len() < 128 => {
                deps.push(api(path)?);
                flags = rest;
            }
            [op, path, rest @ ..] if op == "--pin" && pin.is_none() => {
                pin = Some(path);
                flags = rest;
            }
            _ => return Err(HELP.into()),
        }
    }
    let report = plan.preflight(&bindings, &deps)?;
    if let Some(path) = pin {
        plan.interface_sha256 = Some(report.interface_sha256.clone());
        let mut bytes = serde_json::to_vec_pretty(&plan).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        if bytes.len() > 1 << 20 {
            bytes = serde_json::to_vec(&plan).map_err(|e| e.to_string())?;
            if bytes.len() > 1 << 20 {
                return Err("pinned plan exceeds host limit".into());
            }
        }
        let mut f = fs::File::create_new(path).map_err(|e| format!("{path}: {e}"))?;
        f.write_all(&bytes)
            .and_then(|_| f.sync_all())
            .map_err(|e| e.to_string())?;
    }
    print(report)
}

#[derive(Deserialize)]
struct Inputs(#[serde(deserialize_with = "crate::packages::unique")] BTreeMap<String, Value>);

pub(super) fn command(args: &[String], access: &[String]) -> Result<()> {
    let (path, mut flags) = args.split_first().ok_or(USAGE)?;
    let plan: Plan = load(path, 1 << 20)?;
    let (mut input, mut state, mut limits) = (None, None, None);
    let mut bindings = BTreeMap::new();
    while !flags.is_empty() {
        match flags {
            [bind, id, archive, policy, rest @ ..] if bind == "--bind" => {
                if bindings.len() >= 32 || bindings.insert(id, (archive, policy)).is_some() {
                    return Err("duplicate or excessive composition bindings".into());
                }
                flags = rest;
            }
            [flag, value, rest @ ..] => {
                match flag.as_str() {
                    "--budget" if limits.is_none() => limits = Some(value.as_str()),
                    "--input" if input.is_none() => input = Some(value.as_str()),
                    "--state" if state.is_none() => state = Some(value.as_str()),
                    _ => return Err(USAGE.into()),
                }
                flags = rest;
            }
            _ => return Err(USAGE.into()),
        }
    }
    let budget: Budget = limits
        .map(|p| load(p, 64 << 10))
        .transpose()?
        .unwrap_or_default();
    if bindings.is_empty()
        || bindings.len() != plan.stages.len()
        || bindings.len() > budget.stages as usize
        || (state.is_some() && input.is_none())
    {
        return Err(USAGE.into());
    }
    if let Some(p) = state {
        // Never replace an input, even through a different spelling or symlink.
        if Path::new(p).try_exists().map_err(|e| e.to_string())? {
            let target = fs::canonicalize(p).map_err(|e| e.to_string())?;
            if args
                .iter()
                .chain(access)
                .filter_map(|s| fs::canonicalize(s).ok())
                .filter(|s| *s == target)
                .count()
                != 1
            {
                return Err("state file conflicts with composition inputs".into());
            }
        }
    }
    let mut bytes_left = budget.archive_bytes;
    let mut loaded = BTreeMap::new();
    for (id, (archive, policy)) in bindings {
        let policy: Policy = load(policy, 2 << 20)?;
        policy.limits.validate()?;
        let cap = bytes_left.min(u64::from(policy.limits.archive_bytes));
        let bytes = read(archive, cap as usize)?;
        bytes_left -= bytes.len() as u64;
        loaded.insert(id.clone(), (bytes, policy));
    }
    let verify = || {
        crate::package_registry::gate_batch(
            access,
            loaded.iter().map(|(id, (bytes, _))| (id, bytes.as_slice())),
        )
    };
    let provenance = verify()?;
    let members = loaded
        .iter()
        .map(|(id, (bytes, policy))| {
            (
                id.clone(),
                Member {
                    archive: bytes,
                    policy: policy.clone(),
                },
            )
        })
        .collect();
    let checkpoint = match state {
        Some(p) if Path::new(p).try_exists().map_err(|e| e.to_string())? => {
            Some(load(p, SAVE_LIMIT)?)
        }
        _ => None,
    };
    let mut graph = if let Some(save) = checkpoint {
        Composition::resume(plan, members, budget, save)?
    } else {
        Composition::link(plan, members, budget)?
    };
    let Some(input) = input else {
        return print(
            serde_json::json!({"description":graph.description(),"provenance":provenance}),
        );
    };
    let Inputs(values) = load(input, 8 << 20)?;
    let receipt = graph.invoke_validated(&values, |_| {
        // Do not publish against stale authorization if the catalog changed
        // during compilation or evaluation. A fresh command can relink it.
        if verify()? != provenance {
            return Err("catalog changed while composing, relink required".into());
        }
        Ok(())
    })?;
    if let Some(p) = state {
        write_bounded(p, &graph.checkpoint(), SAVE_LIMIT as u64)?;
    }
    print(
        serde_json::json!({"plan_sha256":graph.description().plan_sha256,
                             "receipt":receipt,"provenance":provenance}),
    )
}
