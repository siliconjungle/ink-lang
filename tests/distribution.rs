use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn success(command: &mut Command) -> Vec<u8> {
    let out = command.output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

// The parent Cargo invocation can pin the compiler guest. Installing its
// already-built executable is a separate operation that cannot change it.
fn binary_install() -> Command {
    let mut command = Command::new("python3");
    command
        .env_remove("INK_BUILD_GUEST_FILE")
        .env_remove("INK_BUILD_GUEST_PIN")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tools/install.py"))
        .args(["--binary", env!("CARGO_BIN_EXE_ink")]);
    command
}

#[test]
fn copying_a_binary_cannot_apply_a_guest_pin() {
    for key in ["INK_BUILD_GUEST_FILE", "INK_BUILD_GUEST_PIN"] {
        let out = binary_install()
            .env(key, "invalid")
            .arg("--prefix")
            .arg(env!("CARGO_MANIFEST_DIR"))
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("guest pins apply at build time"));
    }
}

#[test]
fn packaged_build_paths_preserve_flags_and_core_sources() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    success(
        Command::new("python3")
            .current_dir(root)
            .arg("tests/test_portable_build.py"),
    );
}

#[test]
fn compiler_and_tools_can_use_independent_proof_exports() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let work = std::env::temp_dir().join(format!(
        "ink-profiles-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&work).unwrap();
    let outside = work.join("client");
    fs::create_dir(&outside).unwrap();
    for profile in ["compiler", "tools"] {
        let install = work.join(profile);
        let mut command = binary_install();
        command
            .args(["--profile", profile, "--prefix"])
            .arg(&install);
        if profile == "compiler" {
            command
                .env("GIT_NO_LAZY_FETCH", "1")
                .env("GIT_ALLOW_PROTOCOL", "file")
                .env("PIP_NO_INDEX", "1")
                .env("PIP_FIND_LINKS", work.join("missing"));
        }
        success(&mut command);
        let resources = install.join("share/ink");
        let manifest: Value =
            serde_json::from_slice(&fs::read(resources.join("distribution.json")).unwrap())
                .unwrap();
        assert_eq!(manifest["profile"], profile);
        assert!(resources.join("LICENSE").is_file());
        if profile == "compiler" {
            for name in ["LICENSE", "libraries/LIBM-NOTICE.md"] {
                assert_eq!(
                    fs::read(resources.join("licenses/knowledge").join(name)).unwrap(),
                    success(
                        Command::new("git")
                            .current_dir(root.join("knowledge"))
                            .env("GIT_NO_LAZY_FETCH", "1")
                            .args(["show", &format!("HEAD:{name}")])
                    )
                );
            }
        }
        assert!(!resources.join("knowledge/store").exists());
        assert!(!resources.join("knowledge/libraries/proofs").exists());
        assert!(!resources.join("knowledge/index.sqlite").exists());
        assert_eq!(resources.join("python-site").exists(), profile == "tools");
        assert_eq!(resources.join("planner").exists(), profile == "tools");
    }

    // Export in the authoring profile. The canonical store is outside both
    // installations, and the compiler receives only the selected bytes.
    let tools = work.join("tools/share/ink");
    let data: Value = serde_json::from_slice(
        &fs::read(root.join("knowledge/libraries/bit-circuit-admission.json")).unwrap(),
    )
    .unwrap();
    let ident = data["names"]["bit_gate"].as_str().unwrap();
    success(
        Command::new("python3")
            .current_dir(&outside)
            .env("PYTHONPATH", tools.join("knowledge"))
            .args(["-m", "ink_knowledge", "--root"])
            .arg(root.join("knowledge"))
            .arg("--index-dir")
            .arg(work.join("cache"))
            .args(["export", "--sparse", "--entries", ident, "-o", "gate.json"]),
    );
    assert!(!work.join("cache").exists());
    let relocated = work.join("moved compiler");
    fs::rename(work.join("compiler"), &relocated).unwrap();
    let compiler = || {
        let mut cmd = Command::new(
            relocated
                .join("bin")
                .join(format!("ink{}", std::env::consts::EXE_SUFFIX)),
        );
        cmd.current_dir(&outside)
            .env("PATH", "")
            .env_remove("INK_DISTRIBUTION")
            .env_remove("INK_KNOWLEDGE_ROOT");
        cmd
    };
    fs::write(outside.join("main.ink"), "module Client; import \"std:words\" as words; fn bounded(n:u32)->u32{return words.clamp32(n,0,100);}").unwrap();
    fs::write(outside.join("args.json"), "[123]").unwrap();
    let result = success(compiler().args(["run", "main.ink", "bounded", "args.json"]));
    assert_eq!(String::from_utf8(result).unwrap().trim(), "100");
    success(compiler().args(["emit-core", "main.ink", "-o", "core.json"]));
    let checked: Value = serde_json::from_slice(&success(compiler().args([
        "knowledge-check",
        "core.json",
        "gate.json",
    ])))
    .unwrap();
    assert_eq!(checked["status"], "checked");
    assert_eq!(checked["entries"], serde_json::json!([ident]));
    let mut forged: Value =
        serde_json::from_slice(&fs::read(outside.join("gate.json")).unwrap()).unwrap();
    forged["objects"][ident]["payload"] = Value::Null;
    fs::write(
        outside.join("forged.json"),
        serde_json::to_vec(&forged).unwrap(),
    )
    .unwrap();
    assert!(!compiler()
        .args(["knowledge-check", "core.json", "forged.json"])
        .output()
        .unwrap()
        .status
        .success());
    fs::remove_dir_all(work).unwrap();
}

#[test]
fn relocated_install_search_and_independent_offline_replay_need_no_original_paths() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let work = root.join("build/distribution-install-test");
    if work.exists() {
        fs::remove_dir_all(&work).unwrap();
    }
    fs::create_dir_all(&work).unwrap();
    let original = work.join("original prefix");
    success(binary_install().arg("--prefix").arg(&original));
    let refusal = binary_install()
        .arg("--prefix")
        .arg(&original)
        .output()
        .unwrap();
    assert!(!refusal.status.success());
    assert!(original.join("bin/ink").is_file());
    let relocated = work.join("relocated prefix");
    fs::rename(&original, &relocated).unwrap();
    let exe = relocated.join("bin/ink");
    let outside = work.join("outside");
    fs::create_dir_all(&outside).unwrap();
    let resources = relocated.join("share/ink");
    assert!(resources.join("planner/select_implementation.py").is_file());
    assert!(resources.join("planner/ink_planner/objective.py").is_file());
    assert!(resources.join("planner/ink_planner/objective.mjs").is_file());
    assert!(resources.join("runtime/hosts/objective.mjs").is_file());
    assert!(resources.join("knowledge/libraries/prepared_complex_text.ink").is_file());
    assert!(resources
        .join("knowledge/producers/implementation_candidates.py")
        .is_file());
    // Packaging needs a genuine proof corpus, not a performance run over every
    // historical entry. Build it with the relocated knowledge package/view.
    let compact = outside.join("knowledge");
    success(Command::new("python3").args(["-c",r#"import json,sys
from pathlib import Path
from ink_knowledge import Store
assert len(Store(Path(sys.argv[1]).parent.parent).members())>1024
view=json.loads(Path(sys.argv[1]).read_bytes())
objects=[o for o in view['objects'].values()if o['kind']=='rewrite' and o['payload']['from']['sort']=={'Value':'U32'} and o['payload']['from']['node'].get('Op',[None])[0]=='binary:+' and o['payload']['from']['node']['Op'][1][1]['node']=={'Word':0}]
assert objects
Store.publish(sys.argv[2],objects)
"#]).arg(resources.join("knowledge/store/rewrite-view.json")).arg(&compact).env("PYTHONPATH",resources.join("knowledge")));
    let command = || {
        let mut c = Command::new(&exe);
        c.current_dir(&outside)
            .env_remove("INK_DISTRIBUTION")
            .env_remove("INK_KNOWLEDGE_ROOT");
        c
    };
    let doctor: Value = serde_json::from_slice(&success(command().arg("doctor"))).unwrap();
    for resource in doctor["resources"].as_array().unwrap() {
        assert_eq!(resource["available"], true);
        assert!(Path::new(resource["path"].as_str().unwrap()).starts_with(&resources));
    }
    // Proposals use the moved database and producer, not their checkout paths.
    fs::write(outside.join("complex.ink"), include_str!("../examples/prepared-complex-text.ink")).unwrap();
    success(command().args(["emit-core", "complex.ink", "-o", "complex.json"]));
    let action_source = include_str!("../examples/action-transitions.ink");
    fs::write(outside.join("actions.ink"), action_source).unwrap();
    fs::write(
        outside.join("selected.ink"),
        action_source.replace("Rows.remove(key); Rows.remove(key);", "Rows.remove(key);"),
    )
    .unwrap();
    success(command().args(["emit-action-model", "actions.ink", "-o", "before.json"]));
    success(command().args(["emit-action-model", "selected.ink", "-o", "after.json"]));
    success(command().args(["emit-core", "selected.ink", "-o", "selected.json"]));
    success(
        Command::new("python3")
            .arg(resources.join("knowledge/producers/action_replacement.py"))
            .args([
                "before.json",
                "after.json",
                "selected.json",
                "-o",
                "whole-selection.json",
            ])
            .env_remove("INK_KNOWLEDGE_ROOT")
            .current_dir(&outside),
    );
    let whole: Value = serde_json::from_slice(&success(command().args([
        "explain",
        "actions.ink",
        "--selection",
        "whole-selection.json",
    ])))
    .unwrap();
    assert_eq!(
        whole["whole_action_selection"]["semantics"],
        "ink-action-transition-v1"
    );
    assert_eq!(
        whole["selection"]["applied_laws"].as_array().unwrap().len(),
        1
    );
    fs::write(outside.join("main.ink"), "module installed; import \"std:words\" as words; fn identity(x:u32)->u32{return x+0;} fn bounded(x:u32)->u32{return words.clamp32(x,0,100);}").unwrap();
    fs::write(outside.join("args.json"), "[4294967295]").unwrap();
    let value = success(command().args(["run", "main.ink", "bounded", "args.json"]));
    assert_eq!(String::from_utf8(value).unwrap().trim(), "100");

    let info: Value = serde_json::from_slice(&success(
        command()
            .args(["explain", "main.ink", "--search-budget", "16", "--optimise"])
            .arg(compact.join("store/snapshot.json")),
    ))
    .unwrap();
    assert_ne!(info["input_core_sha256"], info["selected_core_sha256"]);
    assert!(!info["selection"]["applied_laws"]
        .as_array()
        .unwrap()
        .is_empty());
    success(
        command()
            .args([
                "build",
                "main.ink",
                "--target",
                "javascript",
                "--search-budget",
                "16",
                "--optimise",
            ])
            .arg(compact.join("store/snapshot.json"))
            .args(["-o", "program.mjs"]),
    );
    let plan: Value =
        serde_json::from_slice(&fs::read(outside.join("program.mjs.plan.json")).unwrap()).unwrap();
    fs::write(
        outside.join("selection.json"),
        serde_json::to_vec(&plan["semantic_package"]).unwrap(),
    )
    .unwrap();

    // Recursive planning also runs solely from the relocated bundle. Select a
    // small published strategy domain to make this packaging check bounded.
    let mut registry: Value = serde_json::from_slice(
        &fs::read(resources.join("knowledge/ink_knowledge/implementation-recipes.json")).unwrap(),
    )
    .unwrap();
    registry["recipes"]
        .as_array_mut()
        .unwrap()
        .retain(|r| r["function"] == "physical");
    fs::write(
        outside.join("registry.json"),
        serde_json::to_vec(&registry).unwrap(),
    )
    .unwrap();
    fs::write(
        outside.join("mapped.ink"),
        "module moved; fn mapped(xs:List<u32>)->List<u32>{return xs.map(fn(x)=>x+1);}",
    )
    .unwrap();
    success(
        command()
            .args(["compile", "mapped.ink", "--optimise"])
            .arg(&compact)
            .args([
                "--registry",
                "registry.json",
                "--target",
                "rust",
                "--search-budget",
                "4",
                "--state-limit",
                "8",
                "--planning-seconds",
                "60",
                "-o",
                "mapped.rs",
            ]),
    );
    let planning: Value = serde_json::from_slice(
        &fs::read(outside.join("mapped.rs.planning.json.receipt.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(planning["status"], "checked");
    assert!(planning["candidates"].as_array().unwrap().len() > 1);
    assert!(planning["coverage"]["entries"].as_u64().unwrap() > 0);
    let selected = fs::read(outside.join("mapped.rs")).unwrap();

    // Separate the producer package and database physically, with no sibling checkout.
    let planner = outside.join("independent planner");
    let knowledge = outside.join("independent database");
    fs::rename(resources.join("planner"), &planner).unwrap();
    fs::rename(resources.join("knowledge"), &knowledge).unwrap();
    let partial: Value = serde_json::from_slice(&success(command().arg("doctor"))).unwrap();
    assert!(partial["resources"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["available"] == false));

    let independent: Value = serde_json::from_slice(&success(
        command()
            .env("INK_DISTRIBUTION", outside.join("missing bundle"))
            .env("INK_KNOWLEDGE_ROOT", &knowledge)
            .args(["explain", "main.ink", "--search-budget", "16", "--optimise"])
            .arg(compact.join("store/snapshot.json"))
            .arg("--search-tool")
            .arg(planner.join("plan.py")),
    ))
    .unwrap();
    assert_eq!(info["selection"], independent["selection"]);
    let no_python = command()
        .env("INK_DISTRIBUTION", outside.join("missing bundle"))
        .env("INK_KNOWLEDGE_ROOT", &knowledge)
        .args(["explain", "main.ink", "--search-budget", "16", "--optimise"])
        .arg(compact.join("store/snapshot.json"))
        .arg("--search-tool")
        .arg(planner.join("plan.py"))
        .arg("--python")
        .arg(outside.join("missing python"))
        .output()
        .unwrap();
    assert!(!no_python.status.success());
    assert!(String::from_utf8_lossy(&no_python.stderr).contains("--python PATH"));

    // Frozen checking cannot accidentally call Python or discover a repository.
    fs::remove_dir_all(&planner).unwrap();
    fs::remove_dir_all(&knowledge).unwrap();
    success(
        command()
            .env("PATH", "")
            .env("INK_DISTRIBUTION", outside.join("missing bundle"))
            .args([
                "compile",
                "mapped.ink",
                "--plan",
                "mapped.rs.planning.json",
                "--target",
                "rust",
                "-o",
                "mapped-replayed.rs",
            ]),
    );
    assert_eq!(
        selected,
        fs::read(outside.join("mapped-replayed.rs")).unwrap()
    );
    let frozen: Value = serde_json::from_slice(&success(
        command()
            .env("PATH", "")
            .env("INK_DISTRIBUTION", outside.join("missing bundle"))
            .args(["explain", "main.ink", "--selection", "selection.json"]),
    ))
    .unwrap();
    assert_eq!(info["selection"], frozen["selection"]);
    assert_eq!(info["checkpoint"], frozen["checkpoint"]);
    assert!(frozen["trust"].as_array().unwrap().len() >= 3);
    let whole_frozen: Value = serde_json::from_slice(&success(
        command()
            .env("PATH", "")
            .env("INK_DISTRIBUTION", outside.join("missing bundle"))
            .args([
                "explain",
                "actions.ink",
                "--selection",
                "whole-selection.json",
            ]),
    ))
    .unwrap();
    assert_eq!(whole["selection"], whole_frozen["selection"]);
    assert_eq!(whole["checkpoint"], whole_frozen["checkpoint"]);
    let unavailable = command()
        .env("INK_DISTRIBUTION", outside.join("missing bundle"))
        .args(["explain", "main.ink", "--optimise", "missing.json"])
        .output()
        .unwrap();
    assert!(!unavailable.status.success());
    let diagnostic = String::from_utf8_lossy(&unavailable.stderr);
    assert!(diagnostic.contains("--search-tool"));
    assert!(diagnostic.contains("Frozen --selection"));

    let mut bad: Value =
        serde_json::from_slice(&fs::read(outside.join("selection.json")).unwrap()).unwrap();
    bad["input_core_sha256"] = Value::String("0".repeat(64));
    fs::write(
        outside.join("bad-selection.json"),
        serde_json::to_vec(&bad).unwrap(),
    )
    .unwrap();
    let rejected = command()
        .args(["explain", "main.ink", "--selection", "bad-selection.json"])
        .output()
        .unwrap();
    assert!(!rejected.status.success());
    assert!(rejected.stdout.is_empty());
}

/// `ink build` defaults to the typed Rust lowering for native executables. The
/// complete C lowering stores every intermediate in a per-call arena, so this
/// million-step loop exhausts it; typed Rust keeps loop values in registers.
#[test]
fn native_build_defaults_to_typed_rust_and_rejects_other_lowerings() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let work = root.join("build/native-default-lowering");
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).unwrap();
    fs::write(
        work.join("main.ink"),
        "module native_default;\n\
         fn mix(n:u64)->u64 {var x:u64=1;var j:u64=0;while j<n limit 65536{var i:u64=0;while i<1024 limit 1024{x=x*6364136223846793005+1442695040888963407;i=i+1;}j=j+1;}return x;}\n\
         state Totals:Table<u64,u64> = Table.empty();\n\
         query mixed(n:u64)->u64 {return mix(n);}\n",
    )
    .unwrap();
    let command = || {
        let mut c = Command::new(env!("CARGO_BIN_EXE_ink"));
        c.current_dir(&work);
        c
    };
    success(command().args(["build", "main.ink", "-o", "program"]));
    // Inlined code from the generated durable storage library can retain
    // an absolute project path even when Cargo's cache is already remapped.
    let program = fs::read(work.join("program")).unwrap();
    for dir in [work.clone(), work.canonicalize().unwrap()] {
        let source = dir.join("program.project");
        let needle = source.to_str().unwrap().as_bytes();
        assert!(!program.windows(needle.len()).any(|w| w == needle));
    }
    let plan: Value = serde_json::from_slice(&fs::read(work.join("program.plan.json")).unwrap()).unwrap();
    assert_eq!(plan["lowering"], "rust");
    assert_eq!(plan["artifact_kind"], "executable");
    fs::write(
        work.join("script.json"),
        r#"[{"pure":"mix","args":[1024]},{"call":"mixed","args":[1024]}]"#,
    )
    .unwrap();
    let out: Value = serde_json::from_slice(&success(
        Command::new(work.join("program")).arg(work.join("script.json")),
    ))
    .unwrap();
    // x_{k+1} = a*x_k + c over 2^20 steps, wrapping at 64 bits.
    let mut x: u64 = 1;
    for _ in 0..1u64 << 20 {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    }
    assert_eq!(out[0], serde_json::json!(x), "{out}");
    assert_eq!(out[1]["result"], serde_json::json!(x), "{out}");
    let refused = command()
        .args(["build", "main.ink", "--lowering", "interpreted", "-o", "other"])
        .output()
        .unwrap();
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("--lowering"));
}
