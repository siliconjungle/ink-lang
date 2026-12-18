#![cfg(ink_bundled_guest)]
use serde_json::json;
use std::path::Path;
use verified_language::{
    packages,
    sandbox::{self, Limits, Policy, Session},
};

#[allow(dead_code)]
#[path = "../sandbox/release_guest.rs"]
mod release_build;

#[path = "support/cli_isolation.rs"]
mod cli_isolation;

fn archive() -> Vec<u8> {
    serde_json::to_vec(&packages::open(Path::new("examples/packages/counter"), None).unwrap())
        .unwrap()
}
fn policy() -> Policy {
    serde_json::from_value(json!({
        "package_sha256": "c97c216e2a57dd5a45d31402496c638d02cec19df2e83b9a46f7b7a4d88c3a25",
        "entries":{"clamp":{},"add":{
          "reads":["ink:sample.counter/v1/Current"],"writes":["ink:sample.counter/v1/Current"],
          "emits":["ink:sample.counter/v1/changed"]
        }},
        "channels":{"ink:sample.counter/v1/changed":{"max_bytes":64,"integers":{"/value":[0,70]}}}
    }))
    .unwrap()
}

#[test]
fn compiler_export_binds_sources_never_overwrites_or_loads_from_runtime_env() {
    use sha2::{Digest, Sha256};
    use std::{fs, process::Command};
    let exe = env!("CARGO_BIN_EXE_ink");
    let base = std::env::temp_dir().join(format!("ink-guest-export-{}", std::process::id()));
    fs::create_dir(&base).unwrap();
    let output = base.join("guest release.wasm");
    let export = || {
        Command::new(exe)
            .args(["sandbox", "export-guest", "-o"])
            .arg(&output)
            .env("INK_BUILD_GUEST_FILE", base.join("missing.wasm"))
            .env("INK_BUILD_GUEST_PIN", "wrong")
            .output()
            .unwrap()
    };
    let first = export();
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let receipt: serde_json::Value = serde_json::from_slice(&first.stdout).unwrap();
    let bytes = fs::read(&output).unwrap();
    assert_eq!(receipt["format"], "ink-compiler-guest-v1");
    assert_eq!(receipt["bytes"], bytes.len());
    assert_eq!(receipt["guest_sha256"], sandbox::guest_digest());
    assert_eq!(
        format!("{:x}", Sha256::digest(&bytes)),
        sandbox::guest_digest()
    );
    assert!(bytes.starts_with(b"\0asm\x01\0\0\0"));
    let source = receipt["sources_sha256"].as_str().unwrap();
    assert_eq!(source.len(), 64);
    let mut hash = Sha256::new();
    hash.update(b"Ink trusted compiler release v1\0");
    for i in (0..64).step_by(2) {
        hash.update([u8::from_str_radix(&source[i..i + 2], 16).unwrap()]);
    }
    hash.update((bytes.len() as u64).to_le_bytes());
    hash.update(&bytes);
    assert_eq!(receipt["release_pin"], format!("{:x}", hash.finalize()));
    // Exercise the actual build-time verifier in a task-local directory.
    let inputs = release_build::sources();
    let expected = receipt["release_pin"].as_str().unwrap();
    assert_eq!(release_build::pin(&inputs, &bytes), expected);
    let mut stale = inputs;
    stale[31] ^= 1;
    let mut changed = bytes.clone();
    *changed.last_mut().unwrap() ^= 1;
    let destination = base.join("ink-guest.wasm");
    for (source, executable) in [(&stale, &bytes), (&inputs, &changed)] {
        let result = std::panic::catch_unwind(|| {
            release_build::install(&base, executable, source, Some(expected));
        });
        assert!(result.is_err());
        assert!(!destination.exists());
    }
    release_build::install(&base, &bytes, &inputs, Some(expected));
    assert_eq!(fs::read(destination).unwrap(), bytes);
    fs::write(&output, b"existing release").unwrap();
    assert!(!export().status.success());
    assert_eq!(fs::read(&output).unwrap(), b"existing release");
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn process_worker_rolls_back_discarded_calls_and_restores_only_accepted_bytes() {
    use sandbox::process::{Mode, ProcessLimits, Worker};
    let launch = || {
        Worker::spawn(
            Path::new(env!("CARGO_BIN_EXE_ink")),
            Mode::Local,
            ProcessLimits::default(),
        )
        .unwrap()
    };
    let bytes = archive();
    let policy = policy();
    let mut session = Session::new(&bytes, policy.clone()).unwrap();
    let mut worker = launch();
    assert_eq!(worker.guest_sha256(), sandbox::guest_digest());
    assert!(worker.status(None).is_err());
    let mut tight = Limits::default();
    tight.compile_fuel = 200;
    assert!(worker.inspect(&bytes, &tight).unwrap_err().contains("fuel"));
    assert!(worker.inspect(b"not an archive", &policy.limits).is_err());
    let inspect = worker.inspect(&bytes, &policy.limits).unwrap();
    assert_eq!(inspect.report, *session.report());
    assert_eq!(inspect.version, None);
    assert_eq!(worker.open(&bytes, &policy, None).unwrap().version, Some(0));
    assert!(worker.open(&bytes, &policy, None).is_err());
    let before = worker.remaining();
    let mut deep = serde_json::Value::Null;
    for _ in 0..80 {
        deep = serde_json::Value::Array(vec![deep]);
    }
    assert!(worker.propose("add", &deep).is_err());
    assert!(worker
        .propose("add", &json!(["\0".repeat(1 << 20)]))
        .is_err());
    assert_eq!(worker.remaining().exchanges, before.exchanges);
    let initial = worker.save().unwrap();
    let proposal = worker.propose("add", &json!([50])).unwrap();
    assert_eq!(proposal.preview().result, json!({"value":50}));
    drop(proposal);
    assert_eq!(worker.save().unwrap(), initial);
    assert!(!worker.status(None).unwrap().reviewing);
    worker
        .propose("add", &json!([4]))
        .unwrap()
        .reject()
        .unwrap();
    assert_eq!(worker.status(None).unwrap().faults, 2);
    assert!(worker.pending(None).unwrap().is_empty());
    let expected = session.invoke("add", &json!([20])).unwrap();
    let outcome = worker
        .propose("add", &json!([20]))
        .unwrap()
        .accept()
        .unwrap();
    assert_eq!(outcome, expected);
    let save = worker.save().unwrap();
    let mut reference = serde_json::to_vec(session.save()).unwrap();
    reference.push(10);
    assert_eq!(save, reference);
    assert_eq!(worker.pending(None).unwrap(), expected.events);
    assert_eq!(worker.status(None).unwrap().faults, 0);
    assert!(worker.propose("add", &json!([60])).is_err());
    assert_eq!(worker.save().unwrap(), save);
    worker.disable(None).unwrap();
    assert!(worker.status(None).unwrap().disabled);
    assert!(worker.propose("clamp", &json!([1])).is_err());
    worker.recover(None).unwrap();
    worker.acknowledge(None, 1, 0).unwrap();
    assert!(worker.pending(None).unwrap().is_empty());
    worker.close();
    worker.close();
    assert!(worker.closed() && worker.save().is_err());
    let mut second = launch();
    assert!(second.open(&bytes, &policy, Some(b"broken")).is_err());
    assert_eq!(
        second.open(&bytes, &policy, Some(&save)).unwrap().version,
        Some(1)
    );
    assert_eq!(second.save().unwrap(), save);
    assert_eq!(
        second
            .propose("add", &json!([7]))
            .unwrap()
            .accept()
            .unwrap()
            .result,
        json!({"value":27})
    );
}

#[test]
fn process_worker_retires_on_wall_time_and_cumulative_limits() {
    use sandbox::process::{Mode, ProcessLimits, Worker};
    use std::time::Duration;
    let ink = Path::new(env!("CARGO_BIN_EXE_ink"));
    assert!(Worker::spawn(Path::new("ink"), Mode::Local, ProcessLimits::default()).is_err());
    let launch = || Worker::spawn(ink, Mode::Local, ProcessLimits::default()).unwrap();
    let bytes = archive();
    let policy = policy();
    let mut worker = launch();
    let start = worker.remaining();
    worker.open(&bytes, &policy, None).unwrap();
    let save = worker.save().unwrap();
    let budget = worker.remaining();
    assert_eq!(budget.exchanges + 2, start.exchanges);
    assert!(budget.active_time < start.active_time);
    assert!(budget.traffic_bytes + ((bytes.len() + save.len()) as u64) < start.traffic_bytes);
    let mut review = worker.propose("add", &json!([20])).unwrap();
    review.restrict(ProcessLimits {
        request_timeout: Duration::from_nanos(1),
        ..budget
    });
    assert!(review.accept().unwrap_err().contains("wall time"));
    assert!(worker.closed());
    let mut worker = launch();
    worker.open(&bytes, &policy, Some(&save)).unwrap();
    assert_eq!(worker.save().unwrap(), save);
    worker.restrict(ProcessLimits {
        exchanges: 1,
        ..budget
    });
    worker.restrict(ProcessLimits::default());
    assert!(worker.propose("ungranted", &json!([])).is_err());
    assert_eq!(worker.remaining().exchanges, 0);
    assert!(worker.save().is_err() && worker.closed());
    let mut worker = launch();
    worker.open(&bytes, &policy, None).unwrap();
    worker.restrict(ProcessLimits {
        traffic_bytes: 64,
        ..budget
    });
    assert!(worker.save().is_err() && worker.closed());
    let mut worker = launch();
    worker.restrict(ProcessLimits {
        active_time: Duration::from_nanos(1),
        ..budget
    });
    assert!(worker.inspect(&bytes, &policy.limits).is_err() && worker.closed());
}

#[test]
fn restricted_checking_recovers_the_original_failing_span_under_metering() {
    let mut unit = packages::open(Path::new("examples/packages/counter"), None)
        .unwrap()
        .root;
    unit.sources.insert(
        "lib.ink".into(),
        "module Counter;\nfn clamp(n:u32)->u32{return false;}".into(),
    );
    unit.manifest.exports = vec!["clamp".to_owned()];
    unit.manifest.schemas.clear();
    let archive = packages::Archive::new(unit, Default::default()).unwrap();
    let bytes = serde_json::to_vec(&archive).unwrap();
    let err = sandbox::inspect(&bytes, &Limits::default()).unwrap_err();
    assert!(
        err.contains("sample.counter/lib.ink:2:29-2:34: expected U32, got Bool"),
        "{err}"
    );
    let tight = Limits {
        compile_fuel: 200,
        ..Limits::default()
    };
    assert!(sandbox::inspect(&bytes, &tight)
        .unwrap_err()
        .contains("fuel"));
}
#[test]
fn checked_effects_and_atomic_recovery() {
    let bytes = archive();
    let mut policy = policy();
    policy.limits.disable_after = 2;
    let mut s = Session::new(&bytes, policy.clone()).unwrap();
    println!("prepare {:?}", s.preparation());
    assert_eq!(s.report().entries["add"].requires, policy.entries["add"]);
    assert_eq!(s.invoke("clamp", &json!([125])).unwrap().result, 100);
    assert!(s.invoke("cap", &json!([])).is_err());
    let first = s.invoke("add", &json!([40])).unwrap();
    println!("apply {:?}", first.usage);
    assert!(first.committed);
    assert_eq!(first.events[0].value, json!({"value":40}));
    let committed = s.save().clone();
    assert!(s
        .invoke("add", &json!([40]))
        .unwrap_err()
        .contains("constraint"));
    assert_eq!(s.save(), &committed);
    assert!(s
        .invoke_validated("add", &json!([1]), |_| Err("veto".into()))
        .is_err());
    assert_eq!(s.save(), &committed);
    assert!(s.disabled());
    assert_eq!(s.faults(), 2);
    assert!(s.invoke("add", &json!([1])).is_err());
    s.recover().unwrap();
    assert_eq!(
        s.invoke("add", &json!([2])).unwrap().result,
        json!({"value":42})
    );
    assert_eq!(s.save().pending.len(), 2);
    s.acknowledge(1, 0).unwrap();
    assert_eq!(s.save().pending.len(), 1);
    let mut bad = committed.clone();
    bad.checkpoint[0] ^= 255;
    assert!(s.restore(bad).is_err());
    assert_eq!(s.save().version, 2);
    s.restore(committed.clone()).unwrap();
    let next = s.invoke("add", &json!([2])).unwrap();
    assert_eq!(next.result, json!({"value":42}));
    assert_eq!(next.version, 2);
    assert_eq!(s.save().pending[0], committed.pending[0]);
    s.disable();
    assert!(s.disabled());
}

#[test]
fn source_and_execution_budgets_and_effect_grants_fail_closed() {
    let bytes = archive();
    for limits in [
        Limits {
            compile_fuel: 100,
            ..Limits::default()
        },
        Limits {
            memory_bytes: 65536,
            ..Limits::default()
        },
        Limits {
            archive_bytes: 100,
            ..Limits::default()
        },
        Limits {
            compile_allocation: 32,
            ..Limits::default()
        },
    ] {
        let error = sandbox::inspect(&bytes, &limits).unwrap_err();
        println!("compile refusal {error}");
    }
    for i in 0..7 {
        let mut p = policy();
        match i {
            0 => p.limits.call_fuel = 100,
            1 => p.limits.call_allocation = 128,
            2 => p.limits.result_bytes = 1,
            3 => p.limits.events_per_call = 0,
            4 => p.limits.state_bytes = 10,
            5 => p.entries.get_mut("add").unwrap().writes.clear(),
            _ => p.limits.pending_bytes = 10,
        }
        let mut s = Session::new(&bytes, p).unwrap();
        let before = s.save().clone();
        let err = s.invoke("add", &json!([1])).unwrap_err();
        assert_eq!(s.save(), &before);
        println!("invocation refusal {err}");
    }
    let mut wrong = policy();
    wrong.package_sha256 = "untrusted".into();
    assert!(Session::new(&bytes, wrong).is_err());
}
#[test]
fn restricted_compiler_does_not_resolve_disk_or_foreign_binary_inputs() {
    let mut a = packages::open(Path::new("examples/packages/counter"), None).unwrap();
    a.root.sources.insert(
        "lib.ink".into(),
        "module X;import \"/tmp/not-a-module.ink\" as z;".into(),
    );
    let bytes = serde_json::to_vec(&a).unwrap();
    assert!(sandbox::inspect(&bytes, &Limits::default())
        .unwrap_err()
        .contains("unsafe import"));
    assert!(sandbox::inspect(b"\0asm\x01\0\0\0", &Limits::default()).is_err());
}

#[test]
fn unwinding_validator_cannot_publish_the_candidate_vm() {
    let mut s = Session::new(&archive(), policy()).unwrap();
    s.invoke("add", &json!([1])).unwrap();
    let initial = s.save().clone();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // Exercise unwind cleanup without invoking the process-wide panic
        // reporter during a passing test run.
        let _ = s.invoke_validated("add", &json!([2]), |_| {
            std::panic::resume_unwind(Box::new("validator aborted"))
        });
    }));
    assert!(outcome.is_err());
    assert_eq!(s.faults(), 1);
    assert_eq!(&initial, s.save());
    assert_eq!(
        s.invoke("add", &json!([4])).unwrap().result,
        json!({"value":5})
    );
}
#[test]
fn rejected_candidate_matches_independent_recovery_without_duplicate_delivery() {
    let mut host = policy();
    host.limits.disable_after = 1;
    let mut active = Session::new(&archive(), host.clone()).unwrap();
    let mut replica = Session::new(&archive(), host).unwrap();
    active.invoke("add", &json!([5])).unwrap();
    let original = active.save().clone();
    replica.restore(original.clone()).unwrap();
    let denial = active.invoke_validated("add", &json!([3]), |event| {
        assert_eq!(event.value, json!({"value":8}));
        Err("host declined proposal".into())
    });
    assert_eq!(denial.err().as_deref(), Some("host declined proposal"));
    assert!(active.disabled());
    assert_eq!(active.save(), &original);
    active.recover().unwrap();
    for session in [&mut active, &mut replica] {
        session.acknowledge(1, 0).unwrap();
        session.invoke("add", &json!([4])).unwrap();
    }
    assert_eq!(active.save(), replica.save());
    assert_eq!(active.save().pending.len(), 1);
    assert_eq!(active.save().pending[0].value, json!({"value":9}));
    assert_eq!(active.save().version, 2);
}

#[test]
fn replay_rechecks_every_observation_and_failed_batches_leave_the_file_intact() {
    let base =
        std::path::PathBuf::from("build").join(format!("sandbox-replay-{}", std::process::id()));
    std::fs::create_dir_all(&base).unwrap();
    let path = |s: &str| base.join(s).to_str().unwrap().to_owned();
    let (file, calls, save, record, permissions) = (
        path("archive.inkpkg"),
        path("calls.json"),
        path("state.json"),
        path("record.json"),
        path("permissions.json"),
    );
    std::fs::write(&file, archive()).unwrap();
    std::fs::write(
        &calls,
        r#"[{"entry":"add","arguments":[2]},{"entry":"add","arguments":[3]}]"#,
    )
    .unwrap();
    std::fs::write(&permissions, serde_json::to_vec(&policy()).unwrap()).unwrap();
    let run = || {
        sandbox::command(&[
            "run".into(),
            file.clone(),
            permissions.clone(),
            calls.clone(),
            "--state".into(),
            save.clone(),
            "--record".into(),
            record.clone(),
        ])
    };
    let replay = || {
        sandbox::command(&[
            "replay".into(),
            file.clone(),
            permissions.clone(),
            record.clone(),
        ])
    };
    run().unwrap();
    replay().unwrap();
    let bytes = std::fs::read(&save).unwrap();
    std::fs::write(
        &calls,
        r#"[{"entry":"add","arguments":[2]},{"entry":"add","arguments":[100]}]"#,
    )
    .unwrap();
    assert!(run().is_err());
    assert_eq!(std::fs::read(&save).unwrap(), bytes);
    let mut trace: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
    trace["observations"][1]["result"]["value"] = json!(99);
    std::fs::write(&record, serde_json::to_vec(&trace).unwrap()).unwrap();
    assert!(replay().unwrap_err().contains("diverged at call 1"));
}

#[test]
fn asynchronous_review_holds_the_last_save_and_binds_each_decision() {
    let mut session = Session::new(&archive(), policy()).unwrap();
    session.invoke("add", &json!([3])).unwrap();
    let before = session.save().clone();
    let (ticket, proposal) = session.propose("add", &json!([8])).unwrap();
    assert_eq!(proposal.result, json!({"value":11}));
    assert_eq!(session.save(), &before);
    assert!(session.invoke("clamp", &json!([1])).is_err());
    assert!(session.propose("add", &json!([2])).is_err());
    assert!(session.acknowledge(1, 0).is_err());
    assert!(session.restore(before.clone()).is_err());
    assert!(session.recover().is_err());
    assert!(session.accept(ticket + 1).is_err());
    session.reject(ticket).unwrap();
    assert_eq!(session.faults(), 1);
    assert_eq!(session.save(), &before);
    assert!(session.accept(ticket).is_err());
    let (next, result) = session.propose("add", &json!([2])).unwrap();
    assert_eq!(result.result, json!({"value":5}));
    assert!(session.reject(ticket).is_err());
    assert_eq!(session.accept(next).unwrap().version, 2);
    assert_eq!(session.faults(), 0);
    assert_eq!(session.save().pending.len(), 2);
    assert!(session.accept(next).is_err());
    session.acknowledge(1, 0).unwrap();
    let (last, _) = session.propose("add", &json!([4])).unwrap();
    session.disable();
    assert!(session.accept(last).is_err());
    assert_eq!(session.save().version, 2);
    session.recover().unwrap();
    assert_eq!(
        session.invoke("add", &json!([1])).unwrap().result,
        json!({"value":6})
    );
}

#[test]
fn shared_worker_quota_refuses_spent_launches_even_after_setup_failure() {
    use sandbox::process::{Mode, ProcessLimits, Quota, WorkerPool};
    let q = Quota {
        workers: 1,
        starts: 2,
        ..Quota::default()
    };
    let pool = WorkerPool::new(q, Quota { starts: 1, ..q }).unwrap();
    let fail = |user| {
        pool.spawn(
            user,
            Path::new("relative-path"),
            Mode::Local,
            ProcessLimits::default(),
            32 << 20,
        )
        .err()
        .unwrap()
    };
    assert!(fail(101).contains("absolute"));
    assert!(fail(101).contains("quota"));
    assert_eq!(pool.remaining(101).unwrap().0, Quota { starts: 1, ..q });
    assert!(fail(202).contains("absolute"));
    assert!(fail(303).contains("quota"));
}

#[cfg(any(
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64"),
        target_endian = "little",
        target_pointer_width = "64"
    ),
    target_os = "macos",
    windows
))]
#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "run on the host outside nested sandboxes with an accessible installed executable"
)]
fn isolated_pool_enforces_concurrent_and_lifetime_caps_and_replays() {
    use sandbox::process::{Mode, ProcessLimits, Quota, WorkerPool};
    let memory = 512 << 20;
    let total = Quota {
        workers: 3,
        starts: 6,
        memory_bytes: 2 * memory,
        ..Quota::default()
    };
    let user = Quota {
        workers: 1,
        exchanges: 7,
        ..total
    };
    let pool = WorkerPool::new(total, user).unwrap();
    let exe = Path::new(env!("CARGO_BIN_EXE_ink"));
    let start = |id| pool.spawn(id, exe, Mode::Local, ProcessLimits::default(), memory);
    let mut one = start(7).unwrap();
    assert!(one.isolation().is_some());
    assert_eq!(one.guest_sha256(), sandbox::guest_digest());
    assert!(start(7).is_err());
    let mut two = start(8).unwrap();
    assert!(start(9).is_err());
    let bytes = archive();
    let policy = policy();
    one.open(&bytes, &policy, None).unwrap();
    two.open(&bytes, &policy, None).unwrap();
    let accepted = one.propose("add", &json!([13])).unwrap().accept().unwrap();
    assert_eq!(accepted.result, json!({"value":13}));
    let checkpoint = one.save().unwrap();
    let (all, mine) = pool.remaining(7).unwrap();
    assert_eq!(all.workers, 1);
    assert_eq!(all.memory_bytes, 0);
    assert_eq!(mine.exchanges, 2);
    assert_eq!(mine.traffic_bytes, one.remaining().traffic_bytes);
    assert_eq!(mine.active_time, one.remaining().active_time);
    one.close();
    assert_eq!(pool.remaining(7).unwrap().1.exchanges, 2);
    let mut replacement = start(7).unwrap();
    assert_eq!(
        replacement
            .open(&bytes, &policy, Some(&checkpoint))
            .unwrap()
            .version,
        Some(1)
    );
    assert!(replacement.save().unwrap_err().contains("shared worker"));
    assert!(replacement.closed());
    assert!(start(7).is_err());
    assert!(two.propose("add", &json!(["bad"])).is_err());
    assert_eq!(
        two.propose("add", &json!([13])).unwrap().accept().unwrap(),
        accepted
    );
    assert_eq!(two.save().unwrap(), checkpoint);
    let heap = two.heap_usage().unwrap();
    assert_eq!(heap.limit_bytes as u64, memory);
    assert!(heap.live_bytes > 0 && heap.live_bytes <= heap.peak_reserved_bytes);
    assert!(heap.peak_reserved_bytes <= heap.limit_bytes);
    assert!(
        two.heap_usage().is_err(),
        "telemetry must consume shared capacity"
    );
    two.close();
    let (available, _) = pool.remaining(9).unwrap();
    assert_eq!(available.memory_bytes, total.memory_bytes);
    assert_eq!(available.starts, 3);
    assert!(pool
        .spawn(9, exe, Mode::Local, ProcessLimits::default(), 1)
        .is_err());
    assert_eq!(pool.remaining(9).unwrap().0.workers, total.workers);
}
