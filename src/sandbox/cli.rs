//! Explicit host files for command-line sessions. Paths are never derived from
//! package contents, checked effects or event payloads.
use super::*;
use serde::de::DeserializeOwned;
mod compose;
mod files;
mod generate;
mod runner;
use files::Staged;
use std::{
    borrow::Cow,
    fs,
    io::{Read, Write},
    path::Path,
    time::Instant,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Call {
    entry: String,
    arguments: Value,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Observation {
    version: u64,
    committed: bool,
    result: Value,
    events: Vec<Event>,
    save_sha256: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Recording {
    format: u32,
    guest_sha256: String,
    package_sha256: String,
    policy_sha256: String,
    initial: Save,
    calls: Vec<Call>,
    observations: Vec<Observation>,
}
fn digest<T: Serialize>(v: &T) -> Result<String> {
    use sha2::{Digest, Sha256};
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(v).map_err(|e| e.to_string())?)
    ))
}
fn read(path: &str, cap: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let f = fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
    if !f.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("expected a regular file".into());
    }
    f.take(cap as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > cap {
        return Err("file exceeds host byte limit".into());
    }
    Ok(bytes)
}
fn load<T: DeserializeOwned>(path: &str, cap: usize) -> Result<T> {
    serde_json::from_slice(&read(path, cap)?).map_err(|e| format!("{path}: {e}"))
}
fn print(v: impl Serialize) -> Result<()> {
    println!(
        "{}",
        serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?
    );
    Ok(())
}

pub fn command(args: &[String]) -> Result<()> {
    if let [op, flag, file] = args {
        if op == "export-guest" && flag == "-o" {
            return print(machine::export_guest(Path::new(file))?);
        }
    }
    if args == ["worker", "--stdio"] {
        return process::serve(None);
    }
    if let [op, pipe, flag, bytes] = args {
        if op == "worker" && pipe == "--stdio" && flag == "--isolated" {
            return process::serve(Some(bytes.parse().map_err(|_| "invalid worker memory")?));
        }
    }
    if args.first().is_some_and(|op| op == "doctor") {
        let memory = match &args[1..] {
            [] => 512,
            [flag, n] if flag == "--memory-mib" => n.parse::<u64>().map_err(|_| "expected MiB")?,
            _ => return Err("ink sandbox doctor [--memory-mib N]".into()),
        }
        .checked_mul(1 << 20)
        .ok_or("invalid memory ceiling")?;
        let mut worker = runner::restricted(memory)?;
        let heap = worker.heap_usage()?;
        return print(
            serde_json::json!({"profile":worker.isolation(),"memory_bytes":memory,
            "guest_sha256":worker.guest_sha256(),"isolated":true,"rust_heap":heap}),
        );
    }
    // Reserve the flag before parsing paths or registry options. In particular,
    // a missing value in "--save --isolated" must not consume the request.
    let mut stripped;
    let (args, isolated) = match args.iter().position(|s| s == "--isolated") {
        Some(i)
            if args.first().is_some_and(|op| {
                matches!(
                    op.as_str(),
                    "inspect" | "plan" | "compose" | "run" | "replay" | "bench" | "generate"
                )
            }) =>
        {
            if args[i + 1..].iter().any(|s| s == "--isolated") {
                return Err("duplicate --isolated".into());
            }
            stripped = args.to_vec();
            stripped.remove(i);
            (stripped.as_slice(), true)
        }
        _ => (args, false),
    };
    let first = args
        .iter()
        .position(|s| {
            matches!(
                s.as_str(),
                "--source" | "--cache" | "--trust" | "--offline" | "--token-env"
            )
        })
        .unwrap_or(args.len());
    let (args, access) = args.split_at(first);
    let usage="ink sandbox status | inspect ARCHIVE [--isolated] | generate PLAN --bind LAYER ARCHIVE POLICY ... [--isolated] | run ARCHIVE POLICY CALLS [--isolated] [--state SAVE] [--record TRACE] | replay ARCHIVE POLICY TRACE [--isolated] | bench ARCHIVE POLICY CALLS [--isolated] [--repeat N] [--trust FILE --cache DIR (--source DIR_OR_URL | --offline)]";
    let op = args.first().ok_or(usage)?.as_str();
    if op == "compose" {
        return compose::command(&args[1..], access, isolated);
    }
    if op == "generate" {
        return generate::command(&args[1..], access, isolated);
    }
    if op == "plan" && access.is_empty() {
        return compose::plan(&args[1..], isolated);
    }
    if op == "status" && args.len() == 1 && access.is_empty() {
        return print(
            serde_json::json!({"available":available(),"guest_sha256":available().then(guest_digest),
                "release_pin":available().then_some(option_env!("INK_COMPILER_GUEST_PIN")),
                "limits":Limits::default()}),
        );
    }
    let path = args.get(1).ok_or(usage)?;
    if op == "inspect" && args.len() == 2 {
        let limits = Limits::default();
        let bytes = read(path, limits.archive_bytes as usize)?;
        let provenance = crate::package_registry::gate(access, &bytes)?;
        let (report, usage, profile) = if isolated {
            let mut worker = runner::restricted(runner::MEMORY)?;
            let admitted = worker.inspect(&bytes, &limits)?;
            (admitted.report, admitted.usage, worker.isolation())
        } else {
            let (report, usage) = inspect(&bytes, &limits)?;
            (report, usage, None)
        };
        if crate::package_registry::gate(access, &bytes)? != provenance {
            return Err("catalog changed during inspection".into());
        }
        return runner::reply(
            serde_json::json!({"report":report,"provenance":provenance,"usage":usage,"guest_sha256":guest_digest()}),
            profile,
        );
    }
    if !matches!(op, "run" | "bench" | "replay") || args.len() < 4 {
        return Err(usage.into());
    }
    let policy: Policy = load(&args[2], 2 << 20)?;
    policy.limits.validate()?;
    let pin = digest(&policy)?;
    let bytes = read(path, policy.limits.archive_bytes as usize)?;
    let (mut state, mut record, mut repeat) = (None, None, None::<usize>);
    for pair in args[4..].chunks(2) {
        let value = pair.get(1).ok_or(usage)?.as_str();
        match pair[0].as_str() {
            "--state" if op == "run" && state.is_none() => state = Some(value),
            "--record" if op == "run" && record.is_none() => record = Some(value),
            "--repeat" if op == "bench" && repeat.is_none() => {
                repeat = Some(value.parse().map_err(|_| usage)?)
            }
            _ => return Err(usage.into()),
        }
    }
    files::protect(&args[1..], access, state, record)?;
    let provenance = crate::package_registry::gate(access, &bytes)?;
    let (calls, expected, resume) = if op == "replay" {
        let trace: Recording = load(&args[3], files::TRACE_LIMIT)?;
        if trace.format != 1
            || trace.package_sha256 != policy.package_sha256
            || trace.guest_sha256 != guest_digest()
            || trace.policy_sha256 != pin
            || trace.observations.len() != trace.calls.len()
        {
            return Err("recording identity or length mismatch".into());
        }
        let resume = serde_json::to_vec(&trace.initial).map_err(|e| e.to_string())?;
        (trace.calls, Some(trace.observations), Some(resume))
    } else {
        let resume = files::resume(state, isolated)?;
        (load::<Vec<Call>>(&args[3], 8 << 20)?, None, resume)
    };
    let repeats = repeat.unwrap_or(if op == "bench" { 11 } else { 1 });
    if calls.is_empty() || repeats == 0 || calls.len().saturating_mul(repeats) > 10_000 {
        return Err("expected 1 to 10,000 total calls".into());
    }
    let package_sha256 = policy.package_sha256.clone();
    let start = Instant::now();
    let mut session = runner::Runner::open(&bytes, policy, resume.as_deref(), isolated)?;
    drop(resume);
    let startup_us = start.elapsed().as_micros();
    let profile = session.profile();
    let initial = if record.is_some() {
        Some(session.save()?.into_owned())
    } else {
        None
    };
    let mut last = None;
    let mut observations = Vec::new();
    let mut timings = Vec::new();
    let mut meters = Vec::new();
    let mut total = 0usize;
    for _ in 0..repeats {
        for (i, call) in calls.iter().enumerate() {
            let now = Instant::now();
            let output = session
                .invoke(call)
                .map_err(|e| format!("call {i} ({}): {e}", call.entry))?;
            timings.push(now.elapsed().as_micros());
            meters.push(output.usage);
            if op == "bench" {
                continue;
            }
            let checkpoint = session.save()?;
            let seen = Observation {
                version: output.version,
                committed: output.committed,
                result: output.result,
                events: output.events,
                save_sha256: digest(checkpoint.as_ref())?,
            };
            // Keep the final response from the worker. A local session can
            // borrow its checkpoint again without copying or another request.
            if i + 1 == calls.len() {
                if let Cow::Owned(save) = checkpoint {
                    last = Some(save);
                }
            }
            if expected.as_ref().is_some_and(|v| seen != v[i]) {
                return Err(format!("replay diverged at call {i} ({})", call.entry));
            }
            total += byte_len(&seen)?;
            if total > 16 << 20 {
                return Err("recorded output limit".into());
            }
            observations.push(seen);
        }
    }
    let preparation = session.preparation().clone();
    let final_save = match last {
        Some(save) => Cow::Owned(save),
        None => session.save()?,
    };
    // No external result is visible yet. A revocation or failed refresh
    // during compilation, execution or staging cancels publication.
    let recheck = || -> Result<()> {
        if crate::package_registry::gate(access, &bytes)? != provenance {
            return Err("catalog changed during execution, reopen required".into());
        }
        Ok(())
    };
    if op == "bench" {
        recheck()?;
        let mut sorted = timings.clone();
        sorted.sort_unstable();
        return runner::reply(
            serde_json::json!({"provenance":provenance,"startup_us":startup_us,"prepare":preparation,
            "calls":timings.len(),"median_us":sorted[sorted.len()/2],"p95_us":sorted[(sorted.len()-1)*95/100],
            "us":timings,"usage":meters,"final_save_sha256":digest(final_save.as_ref())?}),
            profile,
        );
    }
    let recording = if let Some(file) = record {
        let trace = Recording {
            format: 1,
            guest_sha256: guest_digest(),
            package_sha256,
            policy_sha256: pin,
            initial: initial.ok_or("missing initial checkpoint")?,
            calls,
            observations,
        };
        let staged = Staged::new(file, &trace, files::TRACE_LIMIT)?;
        observations = trace.observations;
        Some(staged)
    } else {
        None
    };
    let save = state
        .map(|p| Staged::new(p, final_save.as_ref(), files::save_limit(isolated)))
        .transpose()?;
    recheck()?;
    if let Some(file) = recording {
        file.publish()?;
    }
    if let Some(file) = save {
        file.publish()?;
    }
    runner::reply(
        serde_json::json!({"provenance":provenance,"replayed":op=="replay","observations":observations,"usage":meters,"pending_events":final_save.pending.len()}),
        profile,
    )
}
