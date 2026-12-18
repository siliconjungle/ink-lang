//! Invoke the installed entrypoints so that worker launch, IPC, host paths,
//! registry verification, and publication use the actual CLI code.
use serde_json::{json, Value};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};

const EXE: &str = env!("CARGO_BIN_EXE_ink");
const POLICY: &str = "examples/packages/counter/host-policy.json";
const CALLS: &str = "examples/packages/counter/calls.json";
const PLAN: &str = "examples/composition/plan.json";
const INPUT: &str = "examples/composition/inputs.json";

struct Files(PathBuf);
impl Files {
    fn new() -> Self {
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).unwrap();
        let temp = Self(
            std::env::temp_dir().join(format!("ink isolated {:032x}", u128::from_le_bytes(nonce))),
        );
        fs::create_dir(&temp.0).unwrap();
        for name in ["counter", "draw"] {
            let root = format!("examples/packages/{name}");
            successful(exec(&["package", "pack", &root, "-o", &temp.path(name)]));
            successful(exec(&[
                "package",
                "api",
                &root,
                "-o",
                &temp.path(&format!("{name}.inki")),
            ]));
        }
        temp
    }
    fn path(&self, name: &str) -> String {
        self.0.join(name).to_str().unwrap().to_owned()
    }
    fn bytes(&self, name: &str) -> Vec<u8> {
        fs::read(self.path(name)).unwrap()
    }
}
impl Drop for Files {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn exec(args: &[&str]) -> Output {
    Command::new(EXE).args(args).output().unwrap()
}
fn successful(out: Output) -> Vec<u8> {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}
fn sandbox(args: &[&str], isolated: bool) -> Output {
    let mut cmd = vec!["sandbox"];
    cmd.extend_from_slice(args);
    if isolated {
        cmd.push("--isolated");
    }
    exec(&cmd)
}
fn run(args: &[&str], isolated: bool) -> Value {
    let mut data: Value = serde_json::from_slice(&successful(sandbox(args, isolated))).unwrap();
    let profile = data.as_object_mut().unwrap().remove("isolation");
    if isolated {
        static PROFILE: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
        let expected = PROFILE.get_or_init(|| {
            let doctor: Value =
                serde_json::from_slice(&successful(sandbox(&["doctor"], false))).unwrap();
            assert!(doctor["profile"].is_string() && doctor["isolated"] == true);
            doctor["profile"].clone()
        });
        assert_eq!(profile.as_ref(), Some(expected));
    } else {
        assert!(profile.is_none());
    }
    data
}
fn denied(args: &[&str], message: &str) {
    let out = sandbox(args, true);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && out.stdout.is_empty() && err.contains(message),
        "{err}"
    );
}

#[test]
fn cli_rejects_ambiguous_modes_and_output_aliases_before_launch() {
    let files = Files::new();
    let archive = files.path("counter");
    denied(&["inspect", &archive, "--isolated"], "duplicate --isolated");
    let save = files.path("state");
    denied(
        &[
            "run",
            &archive,
            POLICY,
            CALLS,
            "--record",
            &files.path("./state"),
            "--state",
            &save,
        ],
        "separate files",
    );
    assert!(!std::path::Path::new(&save).exists());
    let before = files.bytes("counter");
    denied(
        &["run", &archive, POLICY, CALLS, "--record", &archive],
        "conflicts",
    );
    assert_eq!(files.bytes("counter"), before);
    fs::write(&save, b"").unwrap();
    denied(
        &["run", &archive, POLICY, CALLS, "--state", &save],
        "empty sandbox save",
    );
    assert_eq!(files.bytes("state"), b"");
    #[cfg(unix)]
    {
        let link = files.path("alias");
        std::os::unix::fs::symlink(&archive, &link).unwrap();
        denied(
            &["run", &archive, POLICY, CALLS, "--record", &link],
            "regular sandbox output file",
        );
        assert_eq!(files.bytes("counter"), before);
    }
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
mod live {
    use super::*;

    #[test]
    #[cfg_attr(
        not(target_os = "linux"),
        ignore = "requires a host with native worker launch"
    )]
    fn two_publishers_and_one_revocation_in_the_documented_example() {
        let exe = if cfg!(windows) { "python" } else { "python3" };
        let data = successful(
            Command::new(exe)
                .args(["-B", "examples/composition/publish.py", "--ink", EXE])
                .output()
                .unwrap(),
        );
        let result: Value = serde_json::from_slice(&data).unwrap();
        assert_eq!(result["totals"], json!([3, 6]));
        assert_eq!(
            result["permissions"]["sample"],
            json!({"reads":[],"writes":[],"emits":[]})
        );
        assert_eq!(
            result["permissions"]["total"],
            json!({
                "reads":["ink:sample.counter/v1/Current"],"writes":["ink:sample.counter/v1/Current"],
                "emits":["ink:sample.counter/v1/changed"]
            })
        );
        for key in [
            "revoked_draw_blocked",
            "counter_still_authorized",
            "save_unchanged",
        ] {
            assert_eq!(result[key], true, "{key}");
        }
    }

    #[test]
    #[cfg_attr(
        not(target_os = "linux"),
        ignore = "requires a host with native worker launch"
    )]
    fn isolated_calls_replay_both_ways_and_keep_the_prior_files_after_failure() {
        let files = Files::new();
        let path = files.path("counter");
        let inspect = ["inspect", &path];
        assert_eq!(run(&inspect, false), run(&inspect, true));
        let mut results = vec![];
        for (isolated, label) in [(false, "local"), (true, "child")] {
            let save = files.path(&format!("{label}.save"));
            let record = files.path(&format!("{label}.trace"));
            let run_args = [
                "run", &path, POLICY, CALLS, "--record", &record, "--state", &save,
            ];
            let first = run(&run_args, isolated);
            let second = run(&run_args, isolated);
            let replay = run(&["replay", &path, POLICY, &record], !isolated);
            assert_eq!(replay["replayed"], true);
            assert_eq!(replay["observations"], second["observations"]);
            let bench = run(&["bench", &path, POLICY, CALLS, "--repeat", "2"], isolated);
            assert_eq!(bench["calls"], 6);
            assert_eq!(
                bench["final_save_sha256"],
                second["observations"][2]["save_sha256"]
            );
            results.push((
                first,
                second,
                bench["prepare"].clone(),
                bench["usage"].clone(),
                fs::read(save).unwrap(),
                fs::read(record).unwrap(),
            ));
        }
        assert_eq!(results[0], results[1]);
        let before = (files.bytes("child.save"), files.bytes("child.trace"));
        let calls = files.path("deny");
        fs::write(
            &calls,
            serde_json::to_vec(&json!([
                {"entry":"add","arguments":[2]},{"entry":"cap","arguments":[]}
            ]))
            .unwrap(),
        )
        .unwrap();
        denied(
            &[
                "run",
                &path,
                POLICY,
                &calls,
                "--state",
                &files.path("child.save"),
                "--record",
                &files.path("child.trace"),
            ],
            "call 1",
        );
        assert_eq!(
            before,
            (files.bytes("child.save"), files.bytes("child.trace"))
        );
        let mut policy: Value = serde_json::from_slice(&fs::read(POLICY).unwrap()).unwrap();
        policy["limits"] = json!({"memory_bytes":128<<20});
        let file = files.path("large");
        fs::write(&file, serde_json::to_vec(&policy).unwrap()).unwrap();
        // Valid for the ordinary Wasm session. Isolation must never retry it there.
        denied(&["run", &path, &file, CALLS], "worker profile");
    }

    #[test]
    #[cfg_attr(
        not(target_os = "linux"),
        ignore = "requires a host with native worker launch"
    )]
    fn isolated_preview_and_execution_use_the_same_plan_save_and_receipt() {
        let files = Files::new();
        let sample = files.path("draw");
        let total = files.path("counter");
        let pin = files.path("approved");
        let bindings = [
            "--bind",
            "sample",
            &sample,
            "examples/packages/draw/host-policy.json",
            "--bind",
            "total",
            &total,
            POLICY,
        ];
        let apis = [
            "plan",
            PLAN,
            "--api",
            "total",
            &files.path("counter.inki"),
            "--api",
            "sample",
            &files.path("draw.inki"),
        ];
        let mut review = apis.to_vec();
        review.extend(["--pin", pin.as_str()]);
        assert_eq!(run(&apis, false), run(&review, true));
        let mut args = vec!["compose", pin.as_str()];
        args.extend(bindings);
        assert_eq!(run(&args, false), run(&args, true));
        let mut histories = vec![];
        for (label, isolated) in [("a", true), ("b", false)] {
            let state = files.path(label);
            let mut invoke = args.clone();
            invoke.extend(["--input", INPUT, "--state", &state]);
            let first = run(&invoke, isolated);
            let first_save = files.bytes(label);
            let second = run(&invoke, !isolated);
            assert_eq!(first["receipt"]["outputs"]["total"]["value"], 3);
            assert_eq!(second["receipt"]["outputs"]["total"]["value"], 6);
            histories.push((first, first_save, second, files.bytes(label)));
        }
        assert_eq!(histories[0], histories[1]);
        let mut bad = args.clone();
        let state = files.path("a");
        let input = files.path("bad.json");
        fs::write(&input, br#"{"seed":17}"#).unwrap();
        bad.extend(["--state", &state, "--input", &input]);
        denied(&bad, "missing or extra composition inputs");
        assert_eq!(files.bytes("a"), histories[0].3);
        let mut alias = args.clone();
        alias.extend(["--state", &input, "--input", &input]);
        denied(&alias, "conflicts");
        assert_eq!(fs::read(input.as_str()).unwrap(), br#"{"seed":17}"#);
        fs::write(&state, b"").unwrap();
        denied(&bad, "empty sandbox save");
        assert!(files.bytes("a").is_empty());
        let mut changed: Value = serde_json::from_slice(&files.bytes("approved")).unwrap();
        changed["interface_sha256"] = json!("0".repeat(64));
        fs::write(&pin, serde_json::to_vec(&changed).unwrap()).unwrap();
        denied(&args, "interface");
        let bad_api = files.path("draw.inki");
        fs::write(bad_api, b"{}").unwrap();
        let output = files.path("no-pin");
        let mut request = apis.to_vec();
        request.extend(["--pin", &output]);
        denied(&request, "missing field");
        assert!(!std::path::Path::new(&output).exists());
    }
}
