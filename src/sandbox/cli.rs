//! Explicit host files for command-line sessions. Paths are never derived from
//! package contents, checked effects or event payloads.
use super::*;
use serde::de::DeserializeOwned;
mod compose;
mod generate;
use std::{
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
fn write(path: &str, v: &impl Serialize) -> Result<()> {
    write_bounded(path, v, u64::MAX)
}
fn write_bounded(path: &str, v: &impl Serialize, limit: u64) -> Result<()> {
    let path = Path::new(path);
    let stage = path.with_file_name(format!(
        ".ink-{}-{}.tmp",
        std::process::id(),
        path.file_name()
            .ok_or("output file name")?
            .to_string_lossy()
    ));
    let mut f = fs::File::create_new(&stage).map_err(|e| e.to_string())?;
    let result = (|| -> Result<()> {
        serde_json::to_writer(&mut f, v).map_err(|e| e.to_string())?;
        f.write_all(b"\n").map_err(|e| e.to_string())?;
        if f.metadata().map_err(|e| e.to_string())?.len() > limit {
            return Err("checkpoint exceeds host file limit".into());
        }
        f.sync_all()
            .and_then(|()| fs::rename(&stage, path))
            .map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&stage);
    }
    result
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
        use process::{Mode, ProcessLimits, Quota, WorkerPool};
        let memory = match &args[1..] {
            [] => 512,
            [flag, n] if flag == "--memory-mib" => n.parse::<u64>().map_err(|_| "expected MiB")?,
            _ => return Err("ink sandbox doctor [--memory-mib N]".into()),
        }
        .checked_mul(1 << 20)
        .ok_or("invalid memory ceiling")?;
        let quota = Quota {
            workers: 1,
            starts: 1,
            memory_bytes: memory,
            ..Quota::default()
        };
        let pool = WorkerPool::new(quota, quota)?;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut worker = pool.spawn(0, &exe, Mode::Local, ProcessLimits::default(), memory)?;
        let heap = worker.heap_usage()?;
        return print(
            serde_json::json!({"profile":worker.isolation(),"memory_bytes":memory,
            "guest_sha256":worker.guest_sha256(),"isolated":true,"rust_heap":heap}),
        );
    }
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
    let usage="ink sandbox status | inspect ARCHIVE | generate PLAN --bind LAYER ARCHIVE POLICY ... | run ARCHIVE POLICY CALLS [--state SAVE] [--record TRACE] | replay ARCHIVE POLICY TRACE | bench ARCHIVE POLICY CALLS [--repeat N] [--trust FILE --cache DIR (--source DIR_OR_URL | --offline)]";
    let op = args.first().ok_or(usage)?.as_str();
    if op == "compose" {
        return compose::command(&args[1..], access);
    }
    if op == "generate" {
        return generate::command(&args[1..], access);
    }
    if op == "plan" && access.is_empty() {
        return compose::plan(&args[1..]);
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
        let (report, usage) = inspect(&bytes, &limits)?;
        return print(
            serde_json::json!({"report":report,"provenance":provenance,"usage":usage,"guest_sha256":guest_digest()}),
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
    if state.is_some() && state == record {
        return Err("save and recording must be separate files".into());
    }
    let provenance = crate::package_registry::gate(access, &bytes)?;
    let start = Instant::now();
    let mut session = Session::new(&bytes, policy)?;
    let startup_us = start.elapsed().as_micros();
    let mut expected = None;
    let calls = if op == "replay" {
        let trace: Recording = load(&args[3], 64 << 20)?;
        if trace.format != 1
            || trace.package_sha256 != session.report.package_sha256
            || trace.guest_sha256 != guest_digest()
            || trace.policy_sha256 != pin
            || trace.observations.len() != trace.calls.len()
        {
            return Err("recording identity or length mismatch".into());
        }
        session.restore(trace.initial)?;
        expected = Some(trace.observations);
        trace.calls
    } else {
        if let Some(path) = state {
            if Path::new(path).try_exists().map_err(|e| e.to_string())? {
                session.restore(load(path, 96 << 20)?)?;
            }
        }
        load::<Vec<Call>>(&args[3], 8 << 20)?
    };
    let repeats = repeat.unwrap_or(if op == "bench" { 11 } else { 1 });
    if calls.is_empty() || repeats == 0 || calls.len().saturating_mul(repeats) > 10_000 {
        return Err("expected 1 to 10,000 total calls".into());
    }
    let initial = session.save().clone();
    let mut observations = Vec::new();
    let mut timings = Vec::new();
    let mut meters = Vec::new();
    let mut total = 0usize;
    for _ in 0..repeats {
        for (i, call) in calls.iter().enumerate() {
            let now = Instant::now();
            let output = session
                .invoke(&call.entry, &call.arguments)
                .map_err(|e| format!("call {i} ({}): {e}", call.entry))?;
            timings.push(now.elapsed().as_micros());
            meters.push(output.usage);
            if op == "bench" {
                continue;
            }
            let seen = Observation {
                version: output.version,
                committed: output.committed,
                result: output.result,
                events: output.events,
                save_sha256: digest(session.save())?,
            };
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
    if op == "bench" {
        let mut sorted = timings.clone();
        sorted.sort_unstable();
        return print(
            serde_json::json!({"provenance":provenance,"startup_us":startup_us,"prepare":session.preparation(),
            "calls":timings.len(),"median_us":sorted[sorted.len()/2],"p95_us":sorted[(sorted.len()-1)*95/100],
            "us":timings,"usage":meters,"final_save_sha256":digest(session.save())?}),
        );
    }
    let trace = Recording {
        format: 1,
        guest_sha256: guest_digest(),
        package_sha256: session.report.package_sha256.clone(),
        policy_sha256: pin,
        initial,
        calls,
        observations,
    };
    if let Some(file) = record {
        write(file, &trace)?;
    }
    if let Some(file) = state {
        write(file, session.save())?;
    }
    print(
        serde_json::json!({"provenance":provenance,"replayed":op=="replay","observations":trace.observations,"usage":meters,"pending_events":session.save().pending.len()}),
    )
}
