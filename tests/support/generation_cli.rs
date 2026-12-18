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
