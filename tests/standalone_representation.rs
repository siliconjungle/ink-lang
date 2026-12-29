use serde_json::{json, Value};
use std::{fs, path::PathBuf, process::Command};
use verified_language::{
    core::CheckedModule,
    representation::{self, Request},
    stateful::Runtime,
    syntax::parse,
};

fn root(name: &str) -> PathBuf {
    // Also runnable from the small, core+Rust-only validation workspace.
    let root = std::env::var_os("INK_STANDALONE_TEST_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    let output = std::env::var_os("INK_STANDALONE_ARTIFACT_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("build"))
        .join(name);
    fs::create_dir_all(&output).unwrap();
    output
}
fn run(source: &str, request: &Request, calls: Vec<(&str, Value)>, name: &str) {
    let module = CheckedModule::from_source(parse(source).unwrap()).unwrap();
    let checked = representation::check(&module, request).unwrap();
    let mut code = ink_lowering_rust::representation_program::lower(&checked).unwrap();
    for forbidden in [
        "ink_core",
        "ink_runtime",
        "CheckedRepresentation",
        "CheckedDefinition",
        "registry::identity",
        "pub enum Value",
        "Context",
        "logic::Term",
    ] {
        assert!(
            !code.contains(forbidden),
            "generated executable retains {forbidden}"
        );
    }
    let output = root(name);
    let mut source = Runtime::new(module.program().clone()).unwrap();
    let mut oracle = vec![];
    for (action, args) in calls {
        let reply = source.invoke_json(action, &args).unwrap().json();
        oracle.push(json!({"call":action,"args":args,"reply":reply,"snapshot":source.checkpoint_portable().unwrap()}));
    }
    let oracle = serde_json::to_string(&oracle).unwrap();
    code.push_str(&format!("\nconst ORACLE:&str={oracle:?};\n"));
    code.push_str(r#"
fn main(){
 let mut state=State::new().unwrap();
 let calls:Vec<Json>=serde_json::from_str(ORACLE).unwrap();
 for call in &calls{
  let action=call["call"].as_str().unwrap();
  assert_eq!(state.invoke_json(action,&call["args"]).unwrap(),call["reply"]);
  let bytes:Vec<u8>=serde_json::from_value(call["snapshot"].clone()).unwrap();
  assert_eq!(state.checkpoint().unwrap(),bytes);
  state=State::restore(&bytes).unwrap();
  assert_eq!(state.checkpoint().unwrap(),bytes);
 }
 let before=state.checkpoint().unwrap();
 assert_eq!(state.invoke_json("__unknown",&json!([])).unwrap_err(),"unknown action __unknown");
 assert_eq!(state.checkpoint().unwrap(),before);
 // Wrongly typed arguments are errors, never panics (a trap in Wasm), and change nothing.
 for call in &calls{
  let action=call["call"].as_str().unwrap();let args=call["args"].as_array().unwrap();
  assert!(state.invoke_json(action,&json!("not an array")).is_err());
  if !args.is_empty(){assert!(state.invoke_json(action,&json!([])).is_err());}
  for i in 0..args.len(){let mut bad=args.clone();bad[i]=json!({"__wrong":[]});assert!(state.invoke_json(action,&Json::Array(bad)).is_err(),"{action} accepted a wrongly typed argument {i}");}
 }
 assert_eq!(state.checkpoint().unwrap(),before);
 let mut broken=before.clone();broken[12]^=1;assert!(State::restore(&broken).is_err());
 let mut broken=before.clone();let end=broken.len()-1;broken[end]^=1;assert!(State::restore(&broken).is_err());
 assert!(State::restore(&before[..before.len()-1]).is_err());
 state.acknowledge_through(u64::MAX,u64::MAX);
 let acknowledged=state.checkpoint().unwrap();let restored=State::restore(&acknowledged).unwrap();assert_eq!(restored.checkpoint().unwrap(),acknowledged);
 let saved=portable::decode(&state.layout,&acknowledged,SnapshotLimits::default()).unwrap();
 let full=portable::encode(&state.layout,&portable::Logical{version:u64::MAX,..saved},SnapshotLimits::default()).unwrap();
 let mut exhausted=State::restore(&full).unwrap();
 for call in &calls{
  if call["reply"]["committed"]==json!(true){
   assert!(exhausted.invoke_json(call["call"].as_str().unwrap(),&call["args"]).is_err());
   assert_eq!(exhausted.checkpoint().unwrap(),full);break;
  }
 }
 // No call needs snapshot encoding; checkpoint remains the explicit boundary.
 state.layout.roots.clear();
 let call=calls.iter().find(|c|c["reply"]["committed"]==json!(true)).unwrap();
 assert!(state.invoke_json(call["call"].as_str().unwrap(),&call["args"]).is_ok());
 assert!(state.checkpoint().is_err());
 println!("standalone exact replies/snapshots, restore, events, source errors and caller-trusted execution passed");
}
"#);
    fs::create_dir_all(output.join("src")).unwrap();
    fs::write(output.join("src/main.rs"), code).unwrap();
    fs::write(output.join("oracle.json"), oracle).unwrap();
    // The emitted application has only ordinary data/codec dependencies.
    // The fixtures share a target directory for their dependencies. Each
    // executable needs its own name since another build can start before run.
    fs::write(
        output.join("Cargo.toml"),
        format!(
            "[package]\nname=\"{name}\"\nversion=\"0.1.0\"\nedition=\"2021\"\n\
             [workspace]\n[dependencies]\nserde_json=\"1\"\nsha2=\"0.10\"\nnum-bigint=\"0.4\"\n"
        ),
    )
    .unwrap();
    let graph = Command::new("cargo")
        .args(["build", "--offline", "--manifest-path"])
        .arg(output.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(root("standalone-target"))
        .env("CARGO_INCREMENTAL", "0")
        .output()
        .unwrap();
    fs::write(output.join("build.log"), &graph.stderr).unwrap();
    assert!(
        graph.status.success(),
        "{}",
        String::from_utf8_lossy(&graph.stderr)
    );
    let empty = output.join("empty");
    fs::create_dir_all(&empty).unwrap();
    let binary = root("standalone-target")
        .join("debug")
        .join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    let result = Command::new(binary)
        .current_dir(empty)
        .env("PATH", "")
        .output()
        .unwrap();
    fs::write(output.join("run.log"), &result.stdout).unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn compiled_point_candidates_need_no_checker_or_runtime() {
    let source = include_str!("../examples/point-query-delta.ink");
    for (label, request) in [
        (
            "direct",
            include_str!("../knowledge/research/composable-state-current/point-delta/direct.json"),
        ),
        (
            "refresh",
            include_str!("../knowledge/research/composable-state-current/point-delta/refresh.json"),
        ),
        (
            "delta",
            include_str!("../knowledge/research/composable-state-current/point-delta/delta.json"),
        ),
    ] {
        let calls = vec![
            ("zero", json!([])),
            ("replace_zero", json!([9, false])),
            ("erase_zero", json!([true])),
            ("put", json!([0, 7])),
            ("put", json!([17, 42])),
            ("get", json!([17])),
            ("replace_zero", json!([10, false])),
            ("replace_zero", json!([99, true])),
            ("erase_zero", json!([true])),
            ("zero", json!([])),
            ("erase_zero", json!([false])),
            ("zero", json!([])),
            ("put", json!([0, 123])),
            ("zero", json!([])),
        ];
        run(
            source,
            &serde_json::from_str(request).unwrap(),
            calls,
            &format!("standalone-point-{label}"),
        );
    }
}

fn proposal(source: &str, name: &str) -> Request {
    let module = CheckedModule::from_source(parse(source).unwrap()).unwrap();
    let output = root(name);
    fs::write(
        output.join("model.json"),
        serde_json::to_vec(&verified_language::action_model::Projection::derive(&module).unwrap())
            .unwrap(),
    )
    .unwrap();
    let repository = std::env::var_os("INK_STANDALONE_TEST_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    let result = Command::new("python3")
        .arg(repository.join("knowledge/producers/representations.py"))
        .arg(output.join("model.json"))
        .arg("-o")
        .arg(output.join("proposal.json"))
        .current_dir(repository)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let bundle: Value =
        serde_json::from_slice(&fs::read(output.join("proposal.json")).unwrap()).unwrap();
    serde_json::from_value(bundle["requests"][0].clone()).unwrap()
}
#[test]
fn compiled_lists_events_and_reductions_keep_exact_snapshots() {
    let source = include_str!("../examples/list-representations.ink");
    let request = proposal(source, "standalone-list-proposal");
    run(
        source,
        &request,
        vec![
            ("get", json!([0])),
            ("put", json!([0, [1, 2, 3], false])),
            ("put", json!([0, [9, 10], true])),
            ("get", json!([0])),
            ("total", json!([[2, 3, 5]])),
            ("size", json!([[2, 3, 5]])),
            ("put", json!([19, [], false])),
            ("get", json!([19])),
        ],
        "standalone-list",
    );
}
#[test]
fn compiled_nominal_nested_values_and_multiple_tables() {
    let source = r#"module typed_standalone;
enum Error{Failed,} enum Colour{Red,Blue,}
record Item{colour:Colour,values:List<u64>,maybe:Option<u64>,result:Result<u64,Error>,}
state Z:Table<u64,Item> = Table.empty(); state A:Table<u64,u64> = Table.empty();
event item:Item; event number:u64;
change put(key:u64,value:Item,fail:Bool)->Result<Unit,Error> writes(Z) emits(item){Z.remove(key);Z.insert(key,value);emit item(value);if fail{return Err(Error.Failed);}return Ok(());}
change set_a(key:u64,value:u64)->Result<Unit,Error> writes(A) emits(number){A.remove(key);A.insert(key,value);emit number(value);return Ok(());}
query get(key:u64)->Option<Item> reads(Z){return Z.get(key);}
"#;
    let request = proposal(source, "standalone-nominal-proposal");
    let a = json!({"colour":"Colour.Red","values":[1,2],"maybe":{"Some":3},"result":{"Ok":4}});
    let b = json!({"colour":"Colour.Blue","values":[],"maybe":{"None":null},"result":{"Err":"Error.Failed"}});
    run(
        source,
        &request,
        vec![
            ("get", json!([9])),
            ("set_a", json!([2, 43])),
            ("put", json!([9, a, false])),
            ("get", json!([9])),
            ("put", json!([9, b.clone(), true])),
            ("get", json!([9])),
            ("put", json!([9, b, false])),
            ("get", json!([9])),
        ],
        "standalone-nominal",
    );
}

#[test]
fn native_event_views_borrow_state_and_explicit_owned_events_survive_publication() {
    let source=include_str!("../examples/frontier-point-maintenance.ink");
    let request:Request=serde_json::from_str(include_str!("../knowledge/research/dynamic-point/direct.json")).unwrap();
    let module=CheckedModule::from_source(parse(source).unwrap()).unwrap();
    let checked=representation::check(&module,&request).unwrap();
    let output=root("frontier-native-views");
    verified_language::representations::emit(&checked,"rust-wasm",&output).unwrap();
    fs::create_dir_all(output.join("src/bin")).unwrap();
    fs::write(output.join("src/bin/owned.rs"),r#"
use ink_compiled_representation::State;
use serde_json::json;
fn main(){
 let mut state=State::new().unwrap();state.invoke_view_put(0,7).unwrap();
 let first=state.invoke_view_replace(0,13,false).unwrap().into_owned();
 assert!(first.committed);assert_eq!(first.version,2);assert_eq!(first.events.len(),1);assert_eq!(first.events[0].value,json!(13));
 state.acknowledge_through(u64::MAX,u64::MAX);
 let next=state.invoke_view_replace(0,17,false).unwrap().into_owned();
 assert!(next.committed);assert_eq!(next.version,3);assert_eq!(next.events[0].value,json!(17));
 let snapshot=state.checkpoint().unwrap();drop(state);
 let restored=State::restore(&snapshot).unwrap();assert_eq!(restored.version(),3);assert_eq!(restored.outbox_json()[0]["value"],json!(17));
 assert_eq!(first.events[0].value,json!(13));assert_eq!(first.events[0].commit,2);
}
"#).unwrap();
    fs::write(output.join("src/bin/borrowed.rs"),r#"
use ink_compiled_representation::State;
fn main(){
 let mut state=State::new().unwrap();state.invoke_view_put(0,7).unwrap();
 let first=state.invoke_view_replace(0,13,false).unwrap();
 state.invoke_view_replace(0,17,false).unwrap();
 std::hint::black_box(first.events);
}
"#).unwrap();
    let target=root("frontier-native-views-target");
    let args=["--offline","--quiet","--manifest-path"];
    let accepted=Command::new(env!("CARGO")).arg("run").args(args).arg(output.join("Cargo.toml")).args(["--bin","owned","--target-dir"]).arg(&target).output().unwrap();
    fs::write(output.join("owned.log"),&accepted.stderr).unwrap();
    assert!(accepted.status.success(),"{}",String::from_utf8_lossy(&accepted.stderr));
    let rejected=Command::new(env!("CARGO")).arg("check").args(args).arg(output.join("Cargo.toml")).args(["--bin","borrowed","--target-dir"]).arg(&target).output().unwrap();
    fs::write(output.join("borrowed.log"),&rejected.stderr).unwrap();
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("E0499"),"{}",String::from_utf8_lossy(&rejected.stderr));
}

#[test]
fn shared_physical_spines_release_without_allocating_or_losing_live_suffixes() {
    let module = CheckedModule::from_source(
        parse(include_str!("../examples/point-query-delta.ink")).unwrap(),
    )
    .unwrap();
    let request: Request = serde_json::from_str(include_str!(
        "../knowledge/research/composable-state-current/point-delta/direct.json"
    ))
    .unwrap();
    let checked = representation::check(&module, &request).unwrap();
    let mut code = ink_lowering_rust::representation_program::lower(&checked).unwrap();
    let table = &checked.projection().tables[0].datatype;
    code.push_str(&format!("\ntype PhysicalRows = D_{table};\n"));
    code.push_str(r#"
struct CountAlloc;
static COUNT:std::sync::atomic::AtomicBool=std::sync::atomic::AtomicBool::new(false);
static ALLOCS:std::sync::atomic::AtomicUsize=std::sync::atomic::AtomicUsize::new(0);
static FREES:std::sync::atomic::AtomicUsize=std::sync::atomic::AtomicUsize::new(0);
unsafe impl std::alloc::GlobalAlloc for CountAlloc{
 unsafe fn alloc(&self,l:std::alloc::Layout)->*mut u8{
  if COUNT.load(std::sync::atomic::Ordering::Relaxed){ALLOCS.fetch_add(1,std::sync::atomic::Ordering::Relaxed);}
  std::alloc::GlobalAlloc::alloc(&std::alloc::System,l)
 }
 unsafe fn dealloc(&self,p:*mut u8,l:std::alloc::Layout){
  if COUNT.load(std::sync::atomic::Ordering::Relaxed){FREES.fetch_add(1,std::sync::atomic::Ordering::Relaxed);}
  std::alloc::GlobalAlloc::dealloc(&std::alloc::System,p,l)
 }
}
#[global_allocator] static ALLOCATOR:CountAlloc=CountAlloc;
fn main(){
 std::thread::Builder::new().stack_size(1024*1024).spawn(||{
  use std::sync::{Arc,atomic::Ordering::Relaxed};
  assert_eq!(std::mem::size_of::<Option<Arc<PhysicalRows>>>(),std::mem::size_of::<Arc<PhysicalRows>>());
  let mut rows=PhysicalRows::C0;
  for i in 0..100000u64{rows=PhysicalRows::C1(i,i,Some(Arc::new(rows)));}
  let retained=rows.clone();
  COUNT.store(true,Relaxed);drop(rows);COUNT.store(false,Relaxed);
  assert_eq!(ALLOCS.load(Relaxed),0);assert_eq!(FREES.load(Relaxed),0);
  let mut cursor=&retained;let mut length=0;
  while let PhysicalRows::C1(key,value,tail)=cursor{
   assert_eq!(*key,99999-length);assert_eq!(key,value);length+=1;cursor=tail.as_deref().unwrap();
  }
  assert_eq!(length,100000);
  COUNT.store(true,Relaxed);drop(retained);COUNT.store(false,Relaxed);
  assert_eq!(ALLOCS.load(Relaxed),0);assert_eq!(FREES.load(Relaxed),100000);
 }).unwrap().join().unwrap();
 println!("100000 physical nodes: shared suffix retained, exact release, zero allocations, 1 MiB stack");
}
"#);
    let output = root("shared-spine-release");
    fs::create_dir_all(output.join("src")).unwrap();
    fs::write(output.join("src/main.rs"), code).unwrap();
    fs::write(output.join("Cargo.toml"),"[package]\nname=\"shared-spine-release\"\nversion=\"0.1.0\"\nedition=\"2021\"\n[workspace]\n[dependencies]\nserde_json=\"1\"\nsha2=\"0.10\"\nnum-bigint=\"0.4\"\n").unwrap();
    let target = root("standalone-target");
    let result = Command::new("cargo")
        .args(["build", "--offline", "--quiet", "--manifest-path"])
        .arg(output.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&target)
        .output()
        .unwrap();
    fs::write(output.join("build.log"), &result.stderr).unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let result = Command::new(target.join("debug/shared-spine-release"))
        .output()
        .unwrap();
    fs::write(output.join("run.log"), &result.stdout).unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn lean_shared_spine_model_checks_independently() {
    let Some(lean) = std::env::var_os("INK_TEST_LEAN") else {
        assert!(
            std::env::var_os("INK_PARITY_REQUIRE_ALL").is_none(),
            "complete parity requires the independent Lean checker"
        );
        return;
    };
    let result = Command::new(lean)
        .arg("knowledge/research/ownership/SharedSpine.lean")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(!String::from_utf8_lossy(&result.stdout).contains("sorryAx"));
}
