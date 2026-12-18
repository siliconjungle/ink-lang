//! CLI coverage for publication, process hand-off, authority and partial work.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf, process::Command};

const START: &str = "examples/regions/start.json";
const EDIT: &str = "examples/regions/edit.json";
const EXE: &str = env!("CARGO_BIN_EXE_ink");

struct Host(PathBuf);
impl Drop for Host {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl Host {
    fn new() -> Self {
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).unwrap();
        let host = Self(
            std::env::temp_dir().join(format!("ink field {:032x}", u128::from_le_bytes(nonce))),
        );
        fs::create_dir(&host.0).unwrap();
        for name in ["fill", "mosaic"] {
            host.pack(name, name);
        }
        host
    }
    fn pack(&self, name: &str, slot: &str) {
        let example = format!("examples/packages/{name}");
        let archive = self.file(slot);
        let out = Command::new(EXE)
            .args(["package", "pack", &example, "-o", &archive])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        fs::copy(
            format!("{example}/host-policy.json"),
            self.file(&format!("{slot}.json")),
        )
        .unwrap();
    }
    fn file(&self, name: &str) -> String {
        self.0.join(name).to_str().unwrap().to_string()
    }
    fn plan(&self, v: &Value) -> String {
        let file = self.file("plan.json");
        fs::write(&file, serde_json::to_vec_pretty(v).unwrap()).unwrap();
        file
    }
    fn command(&self, plan: &str) -> Command {
        let mut c = Command::new(EXE);
        c.args([
            "sandbox",
            "generate",
            plan,
            "--bind",
            "2",
            &self.file("mosaic"),
            &self.file("mosaic.json"),
            "--bind",
            "1",
            &self.file("fill"),
            &self.file("fill.json"),
        ]);
        c
    }
    fn run(&self, plan: &str, args: &[&str], save: &str) -> Value {
        let out = self
            .command(plan)
            .args(args)
            .args(["--save", &self.file(save)])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let r: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(r["checkpoint_sha256"], digest(&self.file(save)));
        r
    }
    fn denied(&self, plan: &str, args: &[&str], hint: &str) {
        let out = self.command(plan).args(args).output().unwrap();
        assert!(!out.status.success() && out.stdout.is_empty());
        let message = String::from_utf8_lossy(&out.stderr);
        assert!(message.contains(hint), "{message} did not contain {hint}");
    }
}
fn load(path: &str) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}
fn digest(path: &str) -> String {
    format!("{:x}", Sha256::digest(fs::read(path).unwrap()))
}
fn value_at(report: &Value, cell: [i32; 3]) -> Value {
    report["output"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"]["address"] == json!({"layer":2,"cell":cell}))
        .unwrap()["words"]
        .clone()
}

#[test]
fn incremental_edits_resume_in_another_process_and_match_fresh_generation() {
    let h = Host::new();
    let r = h.run(START, &["--workers", "2"], "full");
    assert_eq!(r["status"], "complete");
    assert_eq!(r["demanded"], 31);
    assert_eq!(r["evaluated"], 31);
    assert_eq!(value_at(&r, [0, 0, 0]), json!([77]));
    assert_eq!(value_at(&r, [1, 0, 0]), json!([2]));
    let p = h.run(START, &["--budget", "21"], "partial");
    assert_eq!(p["evaluated"], 21);
    assert_eq!(p["status"], "pending");
    assert!(p["output"].is_null());
    let path = h.file("partial");
    let sha = digest(&path);
    let resume = ["--resume", &path, &sha];
    h.denied(EDIT, &resume, "pending");
    h.denied(START, &["--resume", &path, &"0".repeat(64)], "digest");
    let mut modified = load(START);
    modified["seed"] = json!(8);
    h.denied(&h.plan(&modified), &resume, "graph changed");
    let done = h.run(&h.plan(&load(START)), &resume, "resumed");
    assert_eq!(done["output"], r["output"]);
    assert_eq!(done["checkpoint_sha256"], r["checkpoint_sha256"]);
    assert_eq!(digest(&path), sha);

    let edit = h.run(
        EDIT,
        &["--resume", &h.file("full"), &digest(&h.file("full"))],
        "edit",
    );
    assert_eq!(edit["evaluated"], 4);
    assert_eq!(edit["changed_cells"], 2);
    assert_eq!(edit["output"]["removed"].as_array().unwrap().len(), 2);
    assert_eq!(value_at(&edit, [1, 0, 0]), json!([88]));
    let mut fresh = load(START);
    fresh["writes"]
        .as_array_mut()
        .unwrap()
        .push(load(EDIT)["writes"][0].clone());
    let rebuilt = h.run(&h.plan(&fresh), &["--workers", "2"], "rebuilt");
    assert_eq!(edit["checkpoint_sha256"], rebuilt["checkpoint_sha256"]);
    let noop = h.run(
        EDIT,
        &["--resume", &h.file("edit"), &digest(&h.file("edit"))],
        "noop",
    );
    assert_eq!(noop["evaluated"], 0);
    assert_eq!(noop["checkpoint_sha256"], edit["checkpoint_sha256"]);
    assert!(noop["output"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["changed"] == false));
    // Exactly one hard exclusion, authored on its own source layer.
    let mut veto = load(EDIT);
    veto["writes"] = json!([{"layer":9,"cell":[0,-1,0],"rows":[{"key":1,"words":[0]}]}]);
    let restricted = h.run(
        &h.plan(&veto),
        &["--resume", &h.file("edit"), &digest(&h.file("edit"))],
        "veto",
    );
    assert_eq!(restricted["evaluated"], 1);
    assert_eq!(value_at(&edit, [0, -1, 0]), json!([0]));
    assert_ne!(value_at(&restricted, [0, -1, 0]), json!([0]));
}

#[test]
fn compatible_algorithms_regenerate_the_same_rows_without_sharing_checkpoints() {
    let h = Host::new();
    let old = h.run(START, &[], "complete");
    let pause = h.run(START, &["--budget", "17"], "pause");
    let before = h.run(
        EDIT,
        &[
            "--resume",
            &h.file("complete"),
            old["checkpoint_sha256"].as_str().unwrap(),
        ],
        "before",
    );
    fs::rename(h.file("mosaic"), h.file("ranked")).unwrap();
    fs::rename(h.file("mosaic.json"), h.file("ranked.json")).unwrap();
    h.pack("mosaic-pick", "mosaic");

    for (name, receipt) in [("complete", &old), ("pause", &pause)] {
        let hash = receipt["checkpoint_sha256"].as_str().unwrap();
        h.denied(START, &["--resume", &h.file(name), hash], "graph changed");
        assert_eq!(digest(&h.file(name)), hash);
    }
    let fresh = h.run(START, &[], "fresh");
    assert_ne!(fresh["graph_sha256"], old["graph_sha256"]);
    assert_eq!(fresh["output"], old["output"]);
    let after = h.run(
        EDIT,
        &[
            "--resume",
            &h.file("fresh"),
            fresh["checkpoint_sha256"].as_str().unwrap(),
        ],
        "after",
    );
    assert_eq!(after["evaluated"], 4);
    assert_eq!(after["output"], before["output"]);
}

#[test]
fn a_moving_window_releases_evictions_only_with_the_complete_new_patch() {
    let h = Host::new();
    let mut p = load(START);
    p["demand"][0]["high"] = p["demand"][0]["low"].clone();
    let a = h.run(&h.plan(&p), &[], "a");
    assert_eq!(a["demanded"], 4);
    let b = h.file("a");
    let d = digest(&b);
    p["demand"][0]["low"] = json!([42, 0, 0]);
    p["demand"][0]["high"] = json!([42, 0, 0]);
    let next = h.plan(&p);
    let paused = h.run(&next, &["--resume", &b, &d, "--budget", "2"], "b");
    assert!(paused["output"].is_null());
    let done = h.run(
        &next,
        &["--resume", &h.file("b"), &digest(&h.file("b"))],
        "c",
    );
    let direct = h.run(&next, &["--resume", &b, &d], "d");
    assert_eq!(done, direct);
    let old: Vec<_> = a["output"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].clone())
        .collect();
    assert_eq!(done["output"]["removed"], json!(old));
    p["demand"] = json!([]);
    let clear = h.run(
        &h.plan(&p),
        &["--resume", &h.file("c"), &digest(&h.file("c"))],
        "cleared",
    );
    assert_eq!(clear["demanded"], 0);
    assert_eq!(clear["evaluated"], 0);
    assert_eq!(clear["output"]["rows"], json!([]));
    assert_eq!(clear["output"]["removed"].as_array().unwrap().len(), 4);
}

#[test]
fn generation_never_consumes_the_isolation_request_as_a_path() {
    let h = Host::new();
    let plan = fs::canonicalize(START).unwrap();
    let name = h.file("--isolated");
    for args in [
        &["--save", "--isolated"][..],
        &["--isolated", "--save", "--isolated"][..],
    ] {
        let output = h
            .command(plan.to_str().unwrap())
            .current_dir(&h.0)
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success() && output.stdout.is_empty());
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains("--isolated"), "{error}");
        assert!(!std::path::Path::new(&name).exists());
    }
}

#[test]
fn invalid_requests_and_failed_calls_never_release_a_partial_patch_or_overwrite() {
    let h = Host::new();
    for args in [
        ["--budget", "0"],
        ["--budget", "16385"],
        ["--workers", "0"],
        ["--workers", "5"],
    ] {
        h.denied(START, &args, "invalid generation");
    }
    h.denied(START, &["--bind", "1", "unused", "unused"], "duplicate");
    h.denied(START, &["--budget", "1"], "--save");
    h.denied(EDIT, &[], "demand window");
    let mut p = load(START);
    p["stages"][0]["inputs"][0]["layer"] = json!(2);
    h.denied(&h.plan(&p), &[], "later layer");
    let mut p = load(START);
    p["archive"] = json!("not a host binding");
    h.denied(&h.plan(&p), &[], "unknown field");
    let mut p = load(START);
    p["writes"][1] = p["writes"][0].clone();
    h.denied(&h.plan(&p), &[], "duplicate authored");
    let slot = h.file("keep");
    fs::write(&slot, b"retain").unwrap();
    h.denied(START, &["--budget", "1", "--save", &slot], "publish");
    assert_eq!(fs::read(&slot).unwrap(), b"retain");
    let mut policy = load(&h.file("fill.json"));
    policy["limits"] = json!({"call_fuel":40});
    fs::write(h.file("fill.json"), serde_json::to_vec(&policy).unwrap()).unwrap();
    let out = h.file("denied");
    h.denied(START, &["--save", &out], "generation layer 1 at");
    assert!(!std::path::Path::new(&out).exists());
    policy["entries"] = json!({});
    fs::write(h.file("fill.json"), serde_json::to_vec(&policy).unwrap()).unwrap();
    h.denied(START, &[], "missing generator grant");
    fs::rename(h.file("fill"), h.file("original")).unwrap();
    h.pack("counter", "fill");
    let mut p = load(START);
    p["stages"][0]["entry"] = json!("add");
    h.denied(&h.plan(&p), &[], "pure function");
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
    ignore = "run with OS isolation available outside a nested sandbox"
)]
fn isolated_field_resumes_an_in_process_checkpoint_without_changing_output() {
    let h = Host::new();
    let expected = h.run(START, &[], "baseline");
    h.run(START, &["--budget", "19"], "pause");
    let resumed = h.run(
        START,
        &[
            "--isolated",
            "--workers",
            "2",
            "--resume",
            &h.file("pause"),
            &digest(&h.file("pause")),
        ],
        "restarted",
    );
    assert_eq!(resumed["isolated"], true);
    assert_eq!(resumed["output"], expected["output"]);
    assert_eq!(resumed["checkpoint_sha256"], expected["checkpoint_sha256"]);
}

// A session shares a real pool and a single host-assigned principal for all
// instances, including admissions that fail or are later dropped.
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
mod sessions {
    use super::*;
    use std::{
        collections::BTreeMap,
        path::Path,
        sync::atomic::{AtomicBool, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };
    use verified_language::{
        generation::isolated::{Member, Session, Workers},
        package_registry::{Client, Directory, Trust},
        sandbox::process::{Quota, WorkerPool},
    };

    fn members<'a>(h: &Host, archives: &'a [Vec<u8>; 2]) -> BTreeMap<u32, Member<'a>> {
        ["fill", "mosaic"]
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let policy =
                    serde_json::from_slice(&fs::read(h.file(&format!("{name}.json"))).unwrap())
                        .unwrap();
                (
                    i as u32 + 1,
                    Member {
                        archive: &archives[i],
                        policy,
                    },
                )
            })
            .collect()
    }
    fn pool() -> WorkerPool {
        let quota = Quota {
            starts: 4,
            ..Quota::default()
        };
        WorkerPool::new(quota, quota).unwrap()
    }
    fn registry(args: &[&str]) -> String {
        let out = Command::new(EXE)
            .arg("registry")
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().into()
    }
    fn now() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
    }

    #[test]
    #[cfg_attr(
        not(target_os = "linux"),
        ignore = "requires live restricted worker launch"
    )]
    fn warmed_sessions_preserve_checkpoints_on_cancel_rejection_and_reuse() {
        fn sendable<T: Send>() {}
        sendable::<Session>();
        let h = Host::new();
        let archives = ["fill", "mosaic"].map(|n| fs::read(h.file(n)).unwrap());
        let start = fs::read(START).unwrap();
        let edit = fs::read(EDIT).unwrap();
        let pool = pool();
        let mut workers = Workers::new(&pool, 47, Path::new(EXE));
        workers.per_layer = 5;
        assert!(workers.local(&start, members(&h, &archives)).is_err());
        workers.per_layer = 2;
        assert!(workers
            .local(&vec![b' '; (2 << 20) + 1], members(&h, &archives))
            .is_err());
        assert_eq!(pool.remaining(47).unwrap().0.starts, 4);
        let mut session = workers.local(&start, members(&h, &archives)).unwrap();
        let reserved = pool.remaining(47).unwrap();
        assert_eq!(reserved.0.starts, 0);
        assert_eq!(reserved.1.starts, 0);
        assert_eq!(reserved.0.workers, 0);
        let cancel = AtomicBool::new(false);
        let partial = session
            .generate(&start, 21, None, &cancel, |r| {
                assert!(r.isolated && r.provenance.is_none() && r.output.is_none());
                assert_eq!(r.status, "pending");
                assert_eq!(r.evaluated, 21);
                Ok(())
            })
            .unwrap();
        let denied = session.generate(&edit, 64, Some(partial.resume()), &cancel, |_| panic!());
        assert!(denied.err().unwrap().contains("pending"));
        let mut changed = partial.checkpoint.clone();
        changed[0] ^= 1;
        let denied = session.generate(
            &start,
            64,
            Some((&changed, &partial.checkpoint_sha256)),
            &cancel,
            |_| panic!(),
        );
        assert!(denied.err().unwrap().contains("digest"));
        let deny = session.generate(&start, 64, Some(partial.resume()), &cancel, |r| {
            assert_eq!(r.output.as_ref().unwrap().rows.len(), 31);
            Err("host rejected a proposed field".into())
        });
        assert!(deny.err().unwrap().contains("host rejected"));
        let first = session
            .generate(&start, 64, Some(partial.resume()), &cancel, |r| {
                assert_eq!(r.workers_per_stage, 2);
                Ok(())
            })
            .unwrap();
        let expected = h.run(START, &["--workers", "2", "--isolated"], "fresh");
        assert_eq!(
            serde_json::from_slice::<Value>(&first.receipt).unwrap(),
            expected
        );
        assert_eq!(first.checkpoint, fs::read(h.file("fresh")).unwrap());
        let deny = session.generate(&edit, 64, Some(first.resume()), &cancel, |r| {
            assert_eq!(r.evaluated, 4);
            cancel.store(true, Ordering::Release);
            Ok(())
        });
        assert!(deny.err().unwrap().contains("cancelled"));
        let before = pool.remaining(47).unwrap().0.exchanges;
        assert!(session
            .generate(&edit, 64, None, &cancel, |_| panic!())
            .is_err());
        assert_eq!(before, pool.remaining(47).unwrap().0.exchanges);
        cancel.store(false, Ordering::Release);
        let next = session
            .generate(&edit, 64, Some(first.resume()), &cancel, |r| {
                let output = r.output.as_ref().unwrap();
                assert_eq!(r.evaluated, 4);
                assert_eq!(output.removed.len(), 2);
                assert!(output.rows.iter().any(|v| v.words == [88] && v.changed));
                Ok(())
            })
            .unwrap();
        let noop = session
            .generate(&edit, 64, Some(next.resume()), &cancel, |r| {
                assert_eq!(r.evaluated, 0);
                Ok(())
            })
            .unwrap();
        assert_eq!(noop.checkpoint, next.checkpoint);
        h.run(
            EDIT,
            &["--resume", &h.file("fresh"), &first.checkpoint_sha256],
            "edited",
        );
        assert_eq!(next.checkpoint, fs::read(h.file("edited")).unwrap());
        drop(session);
        let remaining = pool.remaining(47).unwrap();
        assert_eq!(remaining.0.workers, 4);
        assert_eq!(remaining.0.starts, 0);
        assert!(workers.local(&start, members(&h, &archives)).is_err());
    }

    #[test]
    #[cfg_attr(
        not(target_os = "linux"),
        ignore = "requires live restricted worker launch"
    )]
    fn signed_session_rechecks_revocation_during_review_and_before_dispatch() {
        let h = Host::new();
        let archives = ["fill", "mosaic"].map(|n| fs::read(h.file(n)).unwrap());
        let start = fs::read(START).unwrap();
        let (origin, root, trust) = (h.file("origin"), h.file("operator"), h.file("trust"));
        registry(&["keygen", &root]);
        registry(&[
            "init",
            &origin,
            "--id",
            "example.procedural",
            "--root",
            &root,
            "-o",
            &trust,
        ]);
        let mut publishers = vec![];
        for name in ["fill", "mosaic"] {
            let key = h.file(&format!("{name}.key"));
            let who = registry(&["keygen", &key]);
            let sig = h.file(&format!("{name}.signature"));
            registry(&[
                "grant",
                &origin,
                &format!("sample.{name}"),
                &who,
                "--root",
                &root,
            ]);
            registry(&["sign", &h.file(name), "--key", &key, "-o", &sig]);
            registry(&[
                "publish",
                &origin,
                &h.file(name),
                "--signature",
                &sig,
                "--root",
                &root,
            ]);
            publishers.push(who);
        }
        let cache = h.0.join("cache");
        let source = Directory::open(Path::new(&origin)).unwrap();
        let policy: Trust = serde_json::from_slice(&fs::read(trust).unwrap()).unwrap();
        let connect = || Client::connect(Some(&source), &policy, &cache, now()).unwrap();
        let pool = pool();
        let workers = Workers::new(&pool, 7, Path::new(EXE));
        // Even a bad second signature must prevent starting the first worker.
        let mut invalid = archives.clone();
        invalid[1].push(b' ');
        assert!(workers
            .verified(&connect(), &start, members(&h, &invalid))
            .is_err());
        assert_eq!(pool.remaining(7).unwrap().0.starts, 4);
        let mut session = workers
            .verified(&connect(), &start, members(&h, &archives))
            .unwrap();
        let cancel = AtomicBool::new(false);
        let partial = session
            .generate(&start, 21, None, &cancel, |r| {
                let receipts = r.provenance.as_ref().unwrap();
                for (i, publisher) in publishers.iter().enumerate() {
                    assert_eq!(&receipts[&(i + 1).to_string()].release.publisher, publisher);
                }
                Ok(())
            })
            .unwrap();
        let denied = session.generate(&start, 64, Some(partial.resume()), &cancel, |r| {
            assert_eq!(r.status, "complete");
            registry(&[
                "revoke",
                &origin,
                "publisher",
                &publishers[1],
                "--root",
                &root,
            ]);
            let fresh = connect();
            assert!(fresh.verify_archive(&archives[1]).is_err());
            assert!(fresh.verify_archive(&archives[0]).is_ok());
            Ok(())
        });
        assert!(denied.err().unwrap().contains("checkpoint changed"));
        let before = pool.remaining(7).unwrap();
        let denied = session.generate(&start, 64, Some(partial.resume()), &cancel, |_| panic!());
        assert!(denied.err().unwrap().contains("checkpoint changed"));
        assert_eq!(pool.remaining(7).unwrap(), before);
        assert!(workers
            .verified(&connect(), &start, members(&h, &archives))
            .is_err());
        assert_eq!(pool.remaining(7).unwrap(), before);
    }
}
