//! The host specifies every path and data flow. No file name is derived from
//! an archive, stage name, event, checked signature or runtime result.
use super::*;
use composition::{Budget, Composition, Member, Plan};

const USAGE: &str = "ink sandbox compose PLAN --bind ID ARCHIVE POLICY ... [--isolated] [--budget LIMITS] [--input JSON [--state SAVE]] [--trust FILE --cache DIR (--source URL_OR_DIR | --offline)]";

pub(super) fn plan(args: &[String], isolated: bool) -> Result<()> {
    const HELP:&str="ink sandbox plan PLAN --api ID FILE.inki ... [--isolated] [--dependency FILE.inki ...] [--pin NEW_PLAN]";
    let (path, mut flags) = args.split_first().ok_or(HELP)?;
    let plan: Plan = load(path, 1 << 20)?;
    let (mut bindings, mut deps, mut pin) = (BTreeMap::new(), Vec::new(), None);
    let mut remaining = if isolated { 8 << 20 } else { 32 << 20 };
    let mut api = |path: &str| -> Result<Vec<u8>> {
        let bytes = read(path, remaining.min(16 << 20))?;
        remaining -= bytes.len();
        Ok(bytes)
    };
    while !flags.is_empty() {
        match flags {
            [op, id, path, rest @ ..] if op == "--api" && bindings.len() < 32 => {
                if bindings.insert(id.clone(), path).is_some() {
                    return Err("duplicate interface binding".into());
                }
                flags = rest;
            }
            [op, path, rest @ ..] if op == "--dependency" && deps.len() < 128 => {
                deps.push(path);
                flags = rest;
            }
            [op, path, rest @ ..] if op == "--pin" && pin.is_none() => {
                pin = Some(path.as_str());
                flags = rest;
            }
            _ => return Err(HELP.into()),
        }
    }
    if isolated {
        // Untrusted public interfaces stay opaque until the worker parses
        // them. This operation never opens the executable package.
        let files = bindings
            .into_iter()
            .map(|(id, path)| Ok((id, api(path)?)))
            .collect::<Result<BTreeMap<_, _>>>()?;
        let libraries = deps
            .into_iter()
            .map(|path| api(path))
            .collect::<Result<Vec<_>>>()?;
        let interfaces = files
            .iter()
            .map(|(id, v)| (id.clone(), v.as_slice()))
            .collect();
        let dependencies = libraries.iter().map(Vec::as_slice).collect::<Vec<_>>();
        let mut worker = runner::restricted(runner::MEMORY)?;
        let report = worker.plan(&plan, &interfaces, &dependencies)?;
        save_plan(plan, pin, fingerprint(&report, "interface_sha256")?)?;
        return runner::reply(report, worker.isolation());
    }
    let mut decode = |path: &str| -> Result<crate::packages::Interface> {
        serde_json::from_slice(&api(path)?).map_err(|e| format!("{path}: {e}"))
    };
    let interfaces = bindings
        .into_iter()
        .map(|(id, path)| Ok((id, decode(path)?)))
        .collect::<Result<BTreeMap<_, _>>>()?;
    let dependencies = deps
        .into_iter()
        .map(|path| decode(path))
        .collect::<Result<Vec<_>>>()?;
    let report = plan.preflight(&interfaces, &dependencies)?;
    save_plan(plan, pin, &report.interface_sha256)?;
    print(report)
}

fn fingerprint<'a>(report: &'a Value, key: &str) -> Result<&'a str> {
    report
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| format!("missing worker {key}"))
}

fn save_plan(mut plan: Plan, pin: Option<&str>, sha: &str) -> Result<()> {
    if let Some(path) = pin {
        plan.interface_sha256 = Some(sha.to_owned());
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
    Ok(())
}

#[derive(Deserialize)]
struct Inputs(#[serde(deserialize_with = "crate::packages::unique")] BTreeMap<String, Value>);

pub(super) fn command(args: &[String], access: &[String], isolated: bool) -> Result<()> {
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
    files::protect(args, access, state, None)?;
    if isolated && bindings.len() > 4 {
        return Err("expected one to four worker members".into());
    }
    let mut bytes_left = if isolated {
        budget.archive_bytes.min(16 << 20)
    } else {
        budget.archive_bytes
    };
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
    let checkpoint = files::resume(state, isolated)?;
    let recheck = || {
        if verify()? != provenance {
            return Err("catalog changed while composing, relink required".to_string());
        }
        Ok(())
    };
    enum Graph {
        Local(Box<Composition>),
        Child(Box<process::Worker>),
    }
    let (mut graph, plan_sha256, profile) = if isolated {
        let mut worker = runner::restricted(runner::MEMORY)?;
        let info = worker.compose(&plan, members, budget, checkpoint.as_deref())?;
        let description = &info["description"];
        let profile = worker.isolation();
        if input.is_none() {
            recheck()?;
            return runner::reply(
                serde_json::json!({"description":description,"provenance":provenance}),
                profile,
            );
        }
        let sha = fingerprint(description, "plan_sha256")?.to_owned();
        (Graph::Child(Box::new(worker)), sha, profile)
    } else {
        let local = if let Some(bytes) = &checkpoint {
            let save = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
            Composition::resume(plan, members, budget, save)?
        } else {
            Composition::link(plan, members, budget)?
        };
        if input.is_none() {
            recheck()?;
            return print(
                serde_json::json!({"description":local.description(),"provenance":provenance}),
            );
        }
        let sha = local.description().plan_sha256.clone();
        (Graph::Local(Box::new(local)), sha, None)
    };
    drop(checkpoint);
    let Inputs(values) = load(input.ok_or(USAGE)?, 8 << 20)?;
    let receipt = match &mut graph {
        Graph::Local(g) => g.invoke_validated(&values, |_| recheck())?,
        Graph::Child(w) => {
            let review = w.step(&values)?;
            recheck()?;
            review.accept()?
        }
    };
    if let Some(p) = state {
        let saved = match &mut graph {
            Graph::Local(g) => g.checkpoint(),
            Graph::Child(w) => {
                let saved: composition::Checkpoint =
                    serde_json::from_slice(&w.save()?).map_err(|e| e.to_string())?;
                if saved.format != 1 || saved.plan_sha256 != plan_sha256 {
                    return Err("worker returned an incompatible composition checkpoint".into());
                }
                saved
            }
        };
        let pending = Staged::new(p, &saved, files::save_limit(isolated))?;
        recheck()?;
        pending.publish()?;
    }
    runner::reply(
        serde_json::json!({"plan_sha256":plan_sha256,
                             "receipt":receipt,"provenance":provenance}),
        profile,
    )
}
