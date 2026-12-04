use serde_json::{json, Value};
use std::{fs, path::Path, process::Command};
use verified_language::{
    core::CheckedModule, maintained_relations as relations, planning, stateful::Runtime,
    syntax::parse,
};
fn run(command: &mut Command) {
    let result = command.output().unwrap();
    assert!(
        result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
}
fn normal(v: &Value) -> Value {
    match v {
        Value::Number(n) => json!(n.to_string()),
        Value::Array(xs) => Value::Array(xs.iter().map(normal).collect()),
        Value::Object(xs) => {
            Value::Object(xs.iter().map(|(k, v)| (k.clone(), normal(v))).collect())
        }
        _ => v.clone(),
    }
}
#[test]
fn checked_indexes_share_projections_and_preserve_complete_histories() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("build/relational-graph-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("storage-retention.json"),r#"{"schema":1,"keep":[{"path":".","reason":"Active indexed graph correctness validation."}],"safe_to_remove":[]}"#).unwrap();
    let source=format!("{}\nkeep mirror:u64=joined_total(Left.values(),Right.values());\nquery mirrored()->u64 reads(mirror){{return mirror;}}",include_str!("../examples/two-root-word-join.ink"));
    fs::write(root.join("source.ink"), &source).unwrap();
    fs::write(
        root.join("spec.json"),
        include_str!("../examples/two-root-word-join.relations.json"),
    )
    .unwrap();
    run(Command::new("python3")
        .args(["-m", "producers.maintained_relations"])
        .arg(root.join("source.ink"))
        .arg(root.join("spec.json"))
        .args(["--compiler", env!("CARGO_BIN_EXE_ink"), "-o"])
        .arg(root.join("proposal"))
        .env(
            "PYTHONPATH",
            Path::new(env!("CARGO_MANIFEST_DIR")).join("knowledge"),
        )
        .env("INK_COMPILER", env!("CARGO_BIN_EXE_ink")));
    let module = CheckedModule::from_source(parse(&source).unwrap()).unwrap();
    let mut package =
        relations::from_bytes(&fs::read(root.join("proposal/relations.json")).unwrap()).unwrap();
    let mut mirror = package.joins[0].clone();
    mirror.name = "mirror".into();
    package.joins.push(mirror);
    let checked = relations::check(&module, &package).unwrap();
    assert_eq!(checked.package().projections.len(), 2);
    assert_eq!(checked.package().joins.len(), 2);
    // Callback/helper names, opacity and freshly hashed packages cannot prove a
    // false correspondence or alter the literal executable meaning.
    let mut bad = package.clone();
    bad.joins[0].factorisation =
        verified_language::logic::Proof::Refl(verified_language::logic::Term::U64(0));
    assert!(relations::check(&module, &bad).is_err());
    let mut bad = package.clone();
    bad.joins[0].right_replace_proof =
        verified_language::logic::Proof::Refl(verified_language::logic::Term::U64(0));
    assert!(relations::check(&module, &bad).is_err());
    let mut bad = package.clone();
    bad.joins[0].outer = bad.joins[0].inner.clone();
    assert!(relations::check(&module, &bad).is_err());
    let mut bad = package.clone();
    bad.projections.push(bad.projections[0].clone());
    assert!(relations::check(&module, &bad).is_err());
    let changed = CheckedModule::from_source(
        parse(&source.replace("module two_root_word_join;", "module changed_source;")).unwrap(),
    )
    .unwrap();
    assert!(checked.require_module(&changed).is_err());
    let floats = CheckedModule::from_source(
        parse(&source.replace(
            "record Row { identity:u64,",
            "record Row { floating:f32, identity:u64,",
        ))
        .unwrap(),
    )
    .unwrap();
    assert!(relations::subjects(&floats).unwrap().subjects.is_empty());
    let packet = planning::Package {
        schema: 1,
        semantics: planning::SEMANTICS.into(),
        input_core_sha256: module.identity().unwrap(),
        steps: vec![planning::Step::MaintainedRelations(package)],
    };
    let plan = planning::check(&module, &packet).unwrap();
    assert!(verified_language::compiled_plans::emit(
        &plan,
        "webgpu",
        &root.join("unsupported-gpu")
    )
    .is_err());
    let mut extra = packet.clone();
    extra.steps.push(packet.steps[0].clone());
    assert!(planning::check(&module, &extra).is_err());
    fs::write(
        root.join("plan.json"),
        planning::canonical(&packet).unwrap(),
    )
    .unwrap();
    let mut oracle = Runtime::from_checked(&module).unwrap();
    let mut history = vec![];
    let row = |value: u64, key: u64, on: bool| json!({"identity":value.rotate_left(23),"amount":value,"channel":key,"enabled":on});
    // First construction happens inside this failing action. Both cache and source
    // rows must return to their absent before-images, then build afresh on retry.
    let mut calls = vec![
        (
            "both",
            json!([0, row(0, u64::MAX, true), row(7, u64::MAX, true), true]),
        ),
        ("stats", json!([])),
        (
            "both",
            json!([0, row(0, u64::MAX, true), row(7, u64::MAX, true), false]),
        ),
        ("leftPut", json!([1, row(3, u64::MAX, true), false])),
        ("rightPut", json!([1, row(5, u64::MAX, true), false])),
    ];
    let mut seed = 0x8123456789abcdefu64;
    for i in 0..72u64 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let key = seed % 13;
        let group = [0, 1, 2, u64::MAX, 1u64 << 63][i as usize % 5];
        calls.push(if i % 7 == 0 {
            (
                "both",
                json!([
                    key,
                    row(seed, group, true),
                    row(seed.rotate_left(17), group, i % 3 != 0),
                    i % 14 == 0
                ]),
            )
        } else if i % 5 == 0 {
            (
                if i % 2 == 0 {
                    "leftRemove"
                } else {
                    "rightRemove"
                },
                json!([key]),
            )
        } else {
            (
                if i % 2 == 0 { "leftPut" } else { "rightPut" },
                json!([key, row(seed, group, i % 4 != 0), i % 11 == 0]),
            )
        });
    }
    for (name, args) in calls {
        for (name, args) in [
            (name, args),
            ("stats", json!([])),
            ("joined", json!([])),
            ("mirrored", json!([])),
            ("leftGroup", json!([u64::MAX])),
            ("rightGroup", json!([1u64 << 63])),
        ] {
            let reply = oracle.invoke_json(name, &args).unwrap().json();
            let snapshot = oracle.checkpoint_portable().unwrap();
            if name == "joined" || name == "mirrored" || name == "stats" {
                let logical = verified_language::snapshot_wire::decode(
                    &verified_language::snapshot::layout(module.program()).unwrap(),
                    &snapshot,
                    Default::default(),
                )
                .unwrap();
                let mut total = 0u64;
                for (_, a) in &logical.tables[0] {
                    for (_, b) in &logical.tables[1] {
                        if a["enabled"] == true
                            && b["enabled"] == true
                            && a["channel"] == b["channel"]
                        {
                            total = total.wrapping_add(
                                a["amount"]
                                    .as_u64()
                                    .unwrap()
                                    .wrapping_mul(b["amount"].as_u64().unwrap())
                                    .wrapping_add(a["identity"].as_u64().unwrap().wrapping_mul(3))
                                    .wrapping_add(b["identity"].as_u64().unwrap().wrapping_mul(5)),
                            );
                        }
                    }
                }
                assert_eq!(
                    if name == "stats" {
                        &reply["result"]["joined"]
                    } else {
                        &reply["result"]
                    },
                    &json!(total)
                );
            }
            history
                .push(json!({"call":name,"args":args,"reply":normal(&reply),"snapshot":snapshot}));
        }
    }
    fs::write(
        root.join("history.json"),
        serde_json::to_vec(&history).unwrap(),
    )
    .unwrap();
    fs::write(
        root.join("indexed.mjs"),
        ink_lowering_js::lower_planned(&plan).unwrap().javascript,
    )
    .unwrap();
    // The same lifecycle also guards the ordinary native controller: transaction
    // acknowledgement must never resurrect events from rolled-back commits.
    verified_language::runtime::emit_rust_project(
        &ink_lowering_rust::state_native::project_checked(
            &module,
            ink_lowering_rust::state_native::TableStorage::Ordered,
        )
        .unwrap(),
        &root.join("ordinary-native"),
    )
    .unwrap();
    fs::write(root.join("ordinary-native/src/main.rs"), NATIVE).unwrap();
    run(Command::new(env!("CARGO"))
        .args(["build", "--offline", "--quiet", "--manifest-path"])
        .arg(root.join("ordinary-native/Cargo.toml"))
        .arg("--target-dir")
        .arg(root.join("target")));
    run(Command::new(root.join("target/debug/compiled-state")).arg(root.join("history.json")));
    verified_language::runtime::emit_rust_project(
        &ink_lowering_rust::state_native::project_planned(&plan).unwrap(),
        &root.join("native"),
    )
    .unwrap();
    fs::write(root.join("native/src/main.rs"), NATIVE).unwrap();
    run(Command::new(env!("CARGO"))
        .args(["build", "--offline", "--quiet", "--manifest-path"])
        .arg(root.join("native/Cargo.toml"))
        .arg("--target-dir")
        .arg(root.join("target")));
    run(Command::new(root.join("target/debug/compiled-state")).arg(root.join("history.json")));
    let wasm = std::env::var_os("INK_TEST_WASM").is_some();
    if wasm {
        run(Command::new(env!("CARGO"))
            .args([
                "build",
                "--offline",
                "--quiet",
                "--target",
                "wasm32-unknown-unknown",
                "--manifest-path",
            ])
            .arg(root.join("native/Cargo.toml"))
            .arg("--target-dir")
            .arg(root.join("target")));
    }
    fs::write(root.join("run.mjs"), JS).unwrap();
    let mut node = Command::new("node");
    node.arg(root.join("run.mjs"));
    if wasm {
        node.arg("--wasm");
    }
    run(&mut node);
}
const NATIVE: &str = r#"use compiled_state::State;use serde_json::{json,Value};
fn normal(v:&Value)->Value{match v{Value::Number(n)=>json!(n.to_string()),Value::Array(xs)=>Value::Array(xs.iter().map(normal).collect()),Value::Object(xs)=>Value::Object(xs.iter().map(|(k,v)|(k.clone(),normal(v))).collect()),_=>v.clone()}}
fn main(){let history:Vec<Value>=serde_json::from_slice(&std::fs::read(std::env::args().nth(1).unwrap()).unwrap()).unwrap();let mut state=State::new();for(i,s)in history.iter().enumerate(){assert_eq!(normal(&state.invoke_json(s["call"].as_str().unwrap(),&s["args"]).unwrap()),s["reply"],"reply {i}");let bytes:Vec<u8>=serde_json::from_value(s["snapshot"].clone()).unwrap();assert_eq!(state.checkpoint().unwrap(),bytes,"snapshot {i}");if i%19==0{state=State::restore(&bytes).unwrap();}}
let saved=state.checkpoint().unwrap();let before=state.invoke_json("stats",&json!([])).unwrap();state.begin_transaction().unwrap();state.invoke_json("both",&json!([99,{"identity":7,"amount":0,"channel":0,"enabled":true},{"identity":11,"amount":3,"channel":0,"enabled":true},false])).unwrap();state.invoke_json("mirrored",&json!([])).unwrap();state.acknowledge_through(u64::MAX,u64::MAX);state.rollback_transaction();assert_eq!(state.checkpoint().unwrap(),saved);assert_eq!(state.invoke_json("stats",&json!([])).unwrap(),before);
// A cache first constructed during a host transaction must be absent after rollback.
state=State::restore(&saved).unwrap();state.begin_transaction().unwrap();state.invoke_json("joined",&json!([])).unwrap();state.invoke_json("leftRemove",&json!([0])).unwrap();state.rollback_transaction();assert_eq!(state.checkpoint().unwrap(),saved);assert_eq!(state.invoke_json("stats",&json!([])).unwrap(),before);
println!("{} indexed native histories passed",history.len());}"#;
const JS: &str = r#"import fs from'node:fs';import assert from'node:assert/strict';import{createState}from'./indexed.mjs';import{parseExactJSON,StatefulModule}from'./native/state-wasm.mjs';
const normal=v=>typeof v==='bigint'||typeof v==='number'?String(v):Array.isArray(v)?v.map(normal):v&&typeof v==='object'?Object.fromEntries(Object.entries(v).map(([k,v])=>[k,normal(v)])):v;
const history=parseExactJSON(fs.readFileSync(new URL('./history.json',import.meta.url),'utf8')),state=createState();
for(const[i,s]of history.entries()){assert.deepEqual(normal(state.invoke_json(s.call,s.args)),s.reply,`reply ${i}`);assert.deepEqual([...await state.checkpoint()],s.snapshot.map(Number),`snapshot ${i}`);if(i%19===0)await state.restore(Uint8Array.from(s.snapshot.map(Number)));}
const saved=await state.checkpoint(),before=state.invoke_json('stats',[]),row={identity:11n,amount:0n,channel:0n,enabled:true};
state.beginTransaction();state.invoke_json('both',[99n,row,row,false]);state.invoke_json('mirrored',[]);state.acknowledgeThrough(999999n,999999n);state.rollbackTransaction();assert.deepEqual([...await state.checkpoint()],[...saved]);assert.deepEqual(state.invoke_json('stats',[]),before);
await state.restore(saved);state.beginTransaction();state.invoke_json('joined',[]);state.invoke_json('leftRemove',[0n]);state.rollbackTransaction();assert.deepEqual([...await state.checkpoint()],[...saved]);assert.deepEqual(state.invoke_json('stats',[]),before);
const owned=state.invoke_json('stats',[]);owned.result.joined=9n;assert.deepEqual(state.invoke_json('stats',[]),before);await assert.rejects(state.restore(Uint8Array.of(0)));assert.deepEqual([...await state.checkpoint()],[...saved]);
// Bound and prepared entrypoints capture changing composites and preserve the
// same private cache history as ordinary invocation.
const control=createState();await control.restore(saved);await state.restore(saved);
const put=state.bind('leftPut'),joined=state.bind('joined',{resultOnly:true});
const input={identity:7n,amount:0n,channel:18446744073709551615n,enabled:true};
assert.deepEqual(put(88n,input,true),control.invoke_json('leftPut',[88n,{...input},true]));
const token=state.prepare('rightPut',[88n,input,false]);input.amount=123n;input.channel=0n;
assert.deepEqual(state.invokePrepared(token),control.invoke_json('rightPut',[88n,{identity:7n,amount:0n,channel:18446744073709551615n,enabled:true},false]));
assert.equal(joined(),control.invoke_json('joined',[]).result);assert.deepEqual([...await state.checkpoint()],[...await control.checkpoint()]);
if(process.argv.includes('--wasm')){const module=await StatefulModule.instantiate(fs.readFileSync(new URL('./target/wasm32-unknown-unknown/debug/compiled_state.wasm',import.meta.url)));let s=module.create();for(const[i,step]of history.entries()){assert.deepEqual(normal(s.invoke(step.call,step.args)),step.reply,`Wasm reply ${i}`);assert.deepEqual([...s.snapshot()],step.snapshot.map(Number));if(i%19===0){s.dispose();s=module.restore(Uint8Array.from(step.snapshot.map(Number)));}}s.dispose();}
console.log(history.length,'indexed JavaScript/Wasm histories passed');"#;
