use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use verified_language::{
    eval,
    modules::ModuleLimits,
    packages::{self, Archive, Manifest, Unit},
};

fn unit(name: &str, version: &str, code: &str, exports: &[&str], deps: Value) -> Unit {
    let manifest = serde_json::from_value(json!({"format":1,"name":name,"version":version,
        "entry":"lib.ink","files":["lib.ink"],"exports":exports,"dependencies":deps}))
    .unwrap();
    Unit {
        manifest,
        sources: BTreeMap::from([("lib.ink".into(), code.into())]),
    }
}
fn simple(name: &str, v: &str, deps: Value) -> Unit {
    unit(
        name,
        v,
        "module Library; fn value()->u32{return 1;}",
        &["value"],
        deps,
    )
}
fn root(dir: &str) -> PathBuf {
    let p = PathBuf::from("build").join(format!(
        "packages-{dir}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&p).unwrap();
    p
}
fn put(dir: &Path, unit: &Unit) {
    fs::create_dir_all(dir).unwrap();
    fs::write(
        dir.join("ink.json"),
        serde_json::to_vec(&unit.manifest).unwrap(),
    )
    .unwrap();
    for (p, text) in &unit.sources {
        fs::write(dir.join(p), text).unwrap();
    }
}
fn insert(vendor: &Path, unit: &Unit) {
    put(
        &vendor
            .join(&unit.manifest.name)
            .join(unit.manifest.version.to_string()),
        unit,
    )
}
fn cli(args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_ink"))
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}
#[test]
fn an_interface_only_checkout_can_pin_a_plan_without_the_guest_or_archive() {
    use verified_language::sandbox::composition::Plan;
    let dir = root("public-plan");
    for name in ["counter", "draw"] {
        cli(&[
            "package",
            "api",
            &format!("examples/packages/{name}"),
            "-o",
            dir.join(format!("{name}.inki")).to_str().unwrap(),
        ]);
    }
    let plan = include_str!("../examples/composition/plan.json");
    fs::write(dir.join("plan.json"), plan).unwrap();
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_ink"))
            .current_dir(&dir)
            .args([
                "sandbox",
                "plan",
                "plan.json",
                "--api",
                "sample",
                "draw.inki",
                "--api",
                "total",
                "counter.inki",
                "--pin",
                "locked.json",
            ])
            .output()
            .unwrap()
    };
    let report = run();
    assert!(
        report.status.success(),
        "{}",
        String::from_utf8_lossy(&report.stderr)
    );
    let report: Value = serde_json::from_slice(&report.stdout).unwrap();
    let pinned: Plan = serde_json::from_slice(&fs::read(dir.join("locked.json")).unwrap()).unwrap();
    assert_eq!(
        pinned.interface_sha256.as_ref().unwrap(),
        report["interface_sha256"].as_str().unwrap()
    );
    assert_eq!(report["order"], json!(["sample", "total"]));
    assert_eq!(
        report["declared_effects"]["ink:sample.counter/v1/changed"]["emitters"],
        json!(["total"])
    );
    assert_eq!(report["inputs"]["seed"]["ty"], json!("U32"));
    assert!(report.get("guest_sha256").is_none());
    assert!(
        !run().status.success(),
        "must not overwrite an existing plan"
    );
    let mut bad: Value = serde_json::from_slice(&fs::read(dir.join("draw.inki")).unwrap()).unwrap();
    bad["exports"]["draw"]["result"] = json!("Bool");
    fs::write(dir.join("draw.inki"), serde_json::to_vec(&bad).unwrap()).unwrap();
    let refused = run();
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("digest mismatch"));
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 4);
}

#[test]
fn public_plan_checks_transitive_signatures_and_rejects_missing_or_mismatched_owners() {
    use verified_language::sandbox::composition::Plan;
    let data = unit(
        "example.types",
        "1.1.0",
        "module Types; record Row{n:u32,} fn row(n:u32)->Row{return Row{n:n};}",
        &["row", "Row"],
        json!({}),
    );
    let wrap=unit("example.wrap","1.1.0","module Wrap; import \"pkg:t\" as t; record Parcel{r:t.Row,} fn make(n:u32)->Parcel{return Parcel{r:t.row(n)};}",&["make","Parcel"],json!({"t":{"name":"example.types","version":"^1"}}));
    let read = unit(
        "example.read",
        "1.1.0",
        "module Read; import \"pkg:w\" as w; fn show(p:w.Parcel)->u32{return p.r.n;}",
        &["show"],
        json!({"w":{"name":"example.wrap","version":"^1"}}),
    );
    let archive = Archive::new(
        read,
        BTreeMap::from([
            ("example.types".into(), data),
            ("example.wrap".into(), wrap),
        ]),
    )
    .unwrap();
    let (_, mut apis) = archive.compile(ModuleLimits::default()).unwrap();
    let bindings = BTreeMap::from([
        ("make".into(), apis.remove("example.wrap").unwrap()),
        ("read".into(), apis.remove("example.read").unwrap()),
    ]);
    let mut plan: Plan = serde_json::from_value(json!({"format":1,"stages":[
        {"id":"make","entry":"make","arguments":[{"input":"count"}]},
        {"id":"read","entry":"show","arguments":[{"from":"make"}]}
    ],"outputs":["read"]}))
    .unwrap();
    assert!(plan
        .preflight(&bindings, &[])
        .unwrap_err()
        .contains("example.types"));
    let deps = [apis.remove("example.types").unwrap()];
    let first = plan.preflight(&bindings, &deps).unwrap();
    assert_eq!(
        first.stages["make"].result,
        first.stages["read"].params[0].1
    );
    plan.interface_sha256 = Some(first.interface_sha256.clone());
    plan.stages.reverse();
    assert_eq!(
        plan.preflight(&bindings, &deps).unwrap().interface_sha256,
        first.interface_sha256
    );
    plan.outputs.push("make".into());
    assert!(plan
        .preflight(&bindings, &deps)
        .unwrap_err()
        .contains("pin changed"));
    plan.interface_sha256 = None;
    plan.stages[0].entry = "not_public".into();
    assert!(plan
        .preflight(&bindings, &deps)
        .unwrap_err()
        .contains("private"));
}

#[test]
fn published_interfaces_are_independent_locked_and_relocatable() {
    let dir = root("publish");
    let reg = dir.join("registry");
    let reg = reg.to_str().unwrap();
    cli(&[
        "package",
        "publish",
        "examples/packages/counter",
        "--registry",
        reg,
    ]);
    let path = dir.join("moved.inkpkg");
    let name = path.to_str().unwrap();
    cli(&[
        "package",
        "pack",
        "examples/packages/summary",
        "--registry",
        reg,
        "-o",
        name,
    ]);
    let packed = fs::read_to_string(name).unwrap();
    assert!(!packed.contains(reg));
    let linked = packages::open(&path, None).unwrap();
    let (loaded, interfaces) = linked.compile(ModuleLimits::RESTRICTED).unwrap();
    assert_eq!(interfaces.len(), 2);
    let dep = &interfaces["sample.counter"];
    assert!(!dep.exports.contains_key("cap"));
    assert_eq!(
        dep.exports["Count"].schema.as_ref().unwrap().role,
        "component"
    );
    let api = &interfaces["sample.summary"];
    assert_eq!(api.imports["sample.counter"], dep.api_sha256);
    assert!(api.exports["apply"]
        .emits
        .contains("ink:sample.counter/v1/changed"));
    assert_eq!(
        eval::call(
            &loaded.program,
            "preview",
            vec![eval::Value::U32(101)],
            &mut 10000
        )
        .unwrap()
        .json(),
        json!({"value":100})
    );
    let mut runtime = verified_language::stateful::Runtime::new(loaded.program).unwrap();
    let out = runtime.invoke_json("apply", &json!([10])).unwrap();
    assert!(out.committed);
    assert_eq!(out.events.len(), 1);
    let args = dir.join("args.json");
    fs::write(&args, "[115]").unwrap();
    let value: Value =
        serde_json::from_str(&cli(&["run", name, "preview", args.to_str().unwrap()])).unwrap();
    assert_eq!(value, json!({"value":100}));
    let path = Path::new(reg).join("sample.counter/1.0.0/lib.ink");
    fs::write(path, "module Counter;").unwrap();
    assert!(
        packages::open(Path::new("examples/packages/summary"), Some(Path::new(reg)))
            .err()
            .unwrap()
            .contains("pin")
    );
    assert_eq!(
        packages::open(Path::new(name), None)
            .unwrap()
            .identity()
            .unwrap(),
        linked.identity().unwrap()
    );
    assert!(packages::publish(
        &Archive::new(
            linked.dependencies["sample.counter"].clone(),
            BTreeMap::new()
        )
        .unwrap(),
        Path::new(reg)
    )
    .is_err());
}

#[test]
fn backtracking_respects_every_constraint_and_does_not_change_locks_implicitly() {
    let dir = root("resolver");
    let vendor = dir.join("vendor");
    put(
        &dir,
        &simple(
            "root",
            "1.0.0",
            json!({"a":{"name":"a","version":"^1"},"z":{"name":"z","version":"^1"}}),
        ),
    );
    for (v, b) in [("1.4.0", "^2"), ("1.2.0", "^1")] {
        insert(
            &vendor,
            &simple("a", v, json!({"b":{"name":"b","version":b}})),
        );
    }
    insert(
        &vendor,
        &simple("z", "1.0.0", json!({"b":{"name":"b","version":"^1"}})),
    );
    insert(&vendor, &simple("b", "1.0.0", json!({})));
    insert(&vendor, &simple("b", "2.0.0", json!({})));
    let a = packages::resolve(&dir, None).unwrap();
    assert_eq!(a.dependencies["a"].manifest.version.to_string(), "1.2.0");
    fs::write(dir.join("ink.lock"), serde_json::to_vec(&a.lock).unwrap()).unwrap();
    insert(&vendor, &simple("a", "1.8.0", json!({})));
    assert_eq!(packages::open(&dir, None).unwrap().lock, a.lock);
    assert_ne!(packages::resolve(&dir, None).unwrap().lock, a.lock);
    insert(
        &vendor,
        &simple("z", "1.0.0", json!({"b":{"name":"b","version":"^3"}})),
    );
    assert!(packages::resolve(&dir, None).is_err());
}
#[test]
fn sealed_imports_reject_private_names_escapes_and_undeclared_edges() {
    let dep = unit(
        "source",
        "1.0.0",
        "module Shared; fn hidden()->u32{return 9;} fn public()->u32{return hidden();}",
        &["public"],
        json!({}),
    );
    for (edge, call, want) in [
        ("pkg:dep", "dep.hidden()", "private declaration"),
        ("pkg:other", "dep.public()", "no permission"),
        ("../source/lib.ink", "dep.public()", "unsafe import"),
        ("/outside.ink", "dep.public()", "unsafe import"),
        ("pkg:dep", "__ink_implicit()", "reserved linker"),
        (
            "pkg:dep",
            "ink_m0000000000000000000000000000000000000000000000000000000000000000()",
            "reserved linker",
        ),
    ] {
        let main = unit(
            "main",
            "1.0.0",
            &format!("module Shared; import \"{edge}\" as dep; fn run()->u32{{return {call};}}"),
            &["run"],
            json!({"dep":{"name":"source","version":"1"}}),
        );
        let archive =
            Archive::new(main, BTreeMap::from([("source".to_string(), dep.clone())])).unwrap();
        let err = archive.compile(ModuleLimits::default()).err().unwrap();
        assert!(err.contains(want), "{err}");
    }
    let m = unit(
        "main",
        "1.0.0",
        "module Shared; record Hidden{x:u32,} fn run(x:Hidden)->u32{return x.x;}",
        &["run"],
        json!({}),
    );
    assert!(Archive::new(m, BTreeMap::new())
        .unwrap()
        .compile(ModuleLimits::default())
        .err()
        .unwrap()
        .contains("private"));
}
#[test]
fn api_fingerprint_tracks_types_not_private_implementation_or_patch_numbers() {
    let api = |v: &str, code: &str| {
        let a = Archive::new(
            unit("test.pkg", v, code, &["value"], json!({})),
            BTreeMap::new(),
        )
        .unwrap();
        a.compile(ModuleLimits::default())
            .unwrap()
            .1
            .remove("test.pkg")
            .unwrap()
    };
    let a = api("1.0.0", "module X; fn value()->u32{return 1;}");
    let b = api(
        "1.0.1",
        "module X; fn inner()->u32{return 2;}fn value()->u32{return inner();}",
    );
    let c = api("1.0.2", "module X; fn value()->u64{return 2;}");
    assert_eq!(a.api_sha256, b.api_sha256);
    assert_ne!(a.source_sha256, b.source_sha256);
    assert!(packages::compare(&a, &b).unwrap().compatible);
    assert!(!packages::compare(&b, &c).unwrap().compatible);
}
#[test]
fn duplicate_keys_cycles_and_unsafe_manifests_fail() {
    let bad = r#"{"format":1,"name":"a","version":"1.0.0","entry":"x.ink","files":["x.ink"],"exports":[],"dependencies":{"x":{"name":"b","version":"1"},"x":{"name":"c","version":"1"}}}"#;
    assert!(serde_json::from_str::<Manifest>(bad).is_err());
    let mut m = simple("a", "1.0.0", json!({})).manifest;
    for name in [
        "bad\\x.ink",
        "../x.ink",
        "/x.ink",
        "x.ink/../../other.ink",
        "secret.txt",
        "a//x.ink",
    ] {
        m.entry = name.into();
        m.files = vec![name.into()];
        assert!(m.validate().is_err(), "{name}");
    }
    let a = simple("a", "1.0.0", json!({"b":{"name":"b","version":"1"}}));
    let b = simple("b", "1.0.0", json!({"a":{"name":"a","version":"1"}}));
    assert!(Archive::new(a, BTreeMap::from([("b".into(), b)]))
        .unwrap()
        .validate(ModuleLimits::default())
        .is_err());
}
#[cfg(unix)]
#[test]
fn sources_cannot_escape_with_symlinks() {
    let dir = root("links");
    let unit = simple("a", "1.0.0", json!({}));
    fs::write(
        dir.join("ink.json"),
        serde_json::to_vec(&unit.manifest).unwrap(),
    )
    .unwrap();
    std::os::unix::fs::symlink("ink.json", dir.join("lib.ink")).unwrap();
    assert!(packages::resolve(&dir, None)
        .err()
        .unwrap()
        .contains("regular file"));
}
