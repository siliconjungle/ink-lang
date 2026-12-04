use serde_json::{json,Value};
use std::{fs,path::Path,process::Command};
use verified_language::{core::CheckedModule,representation::{self,Request},stateful::Runtime,syntax::parse};

fn run(command:&mut Command){let result=command.output().unwrap();assert!(result.status.success(),"{}\n{}",String::from_utf8_lossy(&result.stdout),String::from_utf8_lossy(&result.stderr));}
fn normal(value:&Value)->Value{match value{Value::Number(n)=>json!(n.to_string()),Value::Array(xs)=>Value::Array(xs.iter().map(normal).collect()),Value::Object(xs)=>Value::Object(xs.iter().map(|(k,v)|(k.clone(),normal(v))).collect()),_=>value.clone()}}

#[test]
fn source_bound_composition_shares_nodes_and_preserves_both_input_histories(){
 check_composition(include_str!("../examples/composed-word-graph.ink"),false);
}

#[test]
fn two_root_word_joins_preserve_dynamic_keys_asymmetric_pairs_and_cross_terms(){
 check_composition(include_str!("../examples/two-root-word-join.ink"),true);
}

fn check_composition(source:&str,dynamic:bool){
 let root=Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("build/composed-graph-{}-{dynamic}",std::process::id()));fs::create_dir_all(&root).unwrap();
 fs::write(root.join("storage-retention.json"),r#"{"schema":1,"keep":[{"path":".","reason":"Active checked graph conformance output; preserve until all validation and source publication finish."}],"safe_to_remove":[]}"#).unwrap();
 let source_path=root.join("source.ink");fs::write(&source_path,source).unwrap();
 run(Command::new("python3").args(["-m","producers.composed_graphs"]).arg(&source_path).args(["--compiler",env!("CARGO_BIN_EXE_ink"),"--query","stats","-o"]).arg(root.join("proposal")).env("PYTHONPATH",Path::new(env!("CARGO_MANIFEST_DIR")).join("knowledge")).env("INK_COMPILER",env!("CARGO_BIN_EXE_ink")));
 let graph:Value=serde_json::from_slice(&fs::read(root.join("proposal/graph.json")).unwrap()).unwrap();
 assert_eq!(graph["nodes"],if dynamic{3}else{4});assert_eq!(graph["roots"],2);assert_eq!(graph["consumers"],json!(["joined","leftTotal","rightTotal","stats"]));
 let module=CheckedModule::from_source(parse(source).unwrap()).unwrap();
 let requests=(0..2).map(|i|serde_json::from_slice::<Request>(&fs::read(root.join(format!("proposal/request-{i}.json"))).unwrap()).unwrap()).collect::<Vec<_>>();
 let checked=requests.iter().map(|request|representation::check(&module,request).unwrap()).collect::<Vec<_>>();
 run(Command::new("python3").arg("-c").arg(FORGE).arg(root.join("proposal/request-1.json")).arg(root.join("forged")).env("PYTHONPATH",Path::new(env!("CARGO_MANIFEST_DIR")).join("knowledge")));
 let forged:Request=serde_json::from_slice(&fs::read(root.join("forged/request.json")).unwrap()).unwrap();
 assert!(representation::check(&module,&forged).is_err(),"rehashing and authenticating a false update proof must not admit it");
 let migration:Value=serde_json::from_slice(&fs::read(root.join("proposal/migration.json")).unwrap()).unwrap();
 representation::check_migration(&checked[0],&checked[1],&serde_json::from_value(migration["knowledge"].clone()).unwrap(),migration["root"].as_str().unwrap()).unwrap();
 let mut oracle=Runtime::from_checked(&module).unwrap();let mut history=vec![];
 let row=|amount:u64,channel:u64,enabled:bool|if dynamic{json!({"identity":amount.rotate_left(23),"amount":amount,"channel":channel,"enabled":enabled})}else{json!({"amount":amount,"channel":channel,"enabled":enabled})};
 let mut calls=vec![("stats",json!([])),("leftPut",json!([0,row(u64::MAX,0,true),false])),("leftPut",json!([1,row(3,0,true),false])),("rightPut",json!([0,row(7,0,true),false])),("both",json!([2,row(11,1,true),row(13,1,true),false])),("both",json!([2,row(17,0,true),row(19,0,true),true]))];
 if dynamic{
  calls.extend([
   ("leftPut",json!([7,row(0,u64::MAX,true),false])),
   ("rightPut",json!([7,row(11,u64::MAX,true),false])),
   ("leftPut",json!([8,row(2,u64::MAX,true),false])),
   ("rightPut",json!([8,row(3,u64::MAX,true),false])),
   ("both",json!([9,row(5,1u64<<63,true),row(7,1u64<<63,true),false])),
   ("both",json!([9,row(13,1u64<<63,true),row(17,1u64<<63,true),true])),
  ]);
 }
 let mut seed=0x9123456789abcdefu64;
 for index in 0..36u64{seed^=seed<<13;seed^=seed>>7;seed^=seed<<17;let key=seed%9;
  calls.push(if index%9==0{("both",json!([key,row(seed,index%3,true),row(seed.rotate_left(11),(index+1)%3,index%2==0),index%18==0]))}
   else if index%5==0{(if index%2==0{"leftRemove"}else{"rightRemove"},json!([key]))}
   else{(if index%2==0{"leftPut"}else{"rightPut"},json!([key,row(seed,index%3,index%4!=0),index%7==0]))});
 }
 for (name,args)in calls{for (name,args)in [(name,args),("stats",json!([])),("joined",json!([])),("leftTotal",json!([])),("rightTotal",json!([]))]{
  let reply=oracle.invoke_json(name,&args).unwrap().json();let snapshot=oracle.checkpoint_portable().unwrap();
  if name=="joined"||name=="stats"{
   let logical=verified_language::snapshot_wire::decode(&verified_language::snapshot::layout(module.program()).unwrap(),&snapshot,Default::default()).unwrap();let mut joined=0u64;
   for(_,a)in &logical.tables[0]{for(_,b)in &logical.tables[1]{if a["enabled"]==true&&b["enabled"]==true&&(dynamic||a["channel"].as_u64().unwrap()<2)&&a["channel"]==b["channel"]{let pair=a["amount"].as_u64().unwrap().wrapping_mul(b["amount"].as_u64().unwrap());let pair=if dynamic{pair.wrapping_add(a["identity"].as_u64().unwrap().wrapping_mul(3)).wrapping_add(b["identity"].as_u64().unwrap().wrapping_mul(5))}else{pair};joined=joined.wrapping_add(pair);}}}
   assert_eq!(if name=="joined"{&reply["result"]}else{&reply["result"]["joined"]},&json!(joined),"independent Cartesian multiplicity/original operation wrapping");
  }
  history.push(json!({"call":name,"args":args,"reply":normal(&reply),"snapshot":snapshot}));
 }
 if dynamic{for key in [0,1,2,u64::MAX,1u64<<63]{for name in ["leftGroup","rightGroup"]{
  let args=json!([key]);let reply=oracle.invoke_json(name,&args).unwrap().json();let snapshot=oracle.checkpoint_portable().unwrap();
  history.push(json!({"call":name,"args":args,"reply":normal(&reply),"snapshot":snapshot}));
 }}}
 }
 fs::write(root.join("history.json"),serde_json::to_vec(&history).unwrap()).unwrap();
 for (index,program)in checked.iter().enumerate(){fs::write(root.join(if index==0{"baseline.mjs"}else{"candidate.mjs"}),ink_lowering_js::representation_program::lower(program).unwrap()).unwrap();}
 fs::write(root.join("run.mjs"),include_str!("composed-graph.mjs").replace("{amount:13n,channel:0n,enabled:true}",if dynamic{"{identity:123n,amount:13n,channel:0n,enabled:true}"}else{"{amount:13n,channel:0n,enabled:true}"}).replace("{amount:17n,channel:0n,enabled:true}",if dynamic{"{identity:456n,amount:17n,channel:0n,enabled:true}"}else{"{amount:17n,channel:0n,enabled:true}"})).unwrap();fs::write(root.join("state-wasm.mjs"),include_str!("../runtime/hosts/state-wasm.mjs")).unwrap();
 verified_language::representations::emit(&checked[1],"rust-wasm",&root.join("native")).unwrap();
 fs::write(root.join("native/src/main.rs"),if dynamic{NATIVE.replace("{\"amount\":13,", "{\"identity\":123,\"amount\":13,").replace("{\"amount\":17,", "{\"identity\":456,\"amount\":17,")}else{NATIVE.to_string()}).unwrap();
 run(Command::new(env!("CARGO")).args(["build","--offline","--quiet","--manifest-path"]).arg(root.join("native/Cargo.toml")).arg("--target-dir").arg(root.join("target")));
 run(Command::new(root.join("target/debug/ink-compiled-representation")).arg(root.join("history.json")));
 let wasm=std::env::var_os("INK_TEST_WASM").is_some();
 if wasm{run(Command::new(env!("CARGO")).args(["build","--offline","--quiet","--target","wasm32-unknown-unknown","--manifest-path"]).arg(root.join("native/Cargo.toml")).arg("--target-dir").arg(root.join("target")));}
 let mut node=Command::new("node");node.arg(root.join("run.mjs"));if wasm{node.arg("--wasm");}run(&mut node);
}

const FORGE:&str=r#"import copy,json,sys
from pathlib import Path
from ink_knowledge import Store,identity
request=json.loads(Path(sys.argv[1]).read_text());objects=request['knowledge']['objects'];old=request['representation'];entry=copy.deepcopy(objects[old]);entry['payload']['actions']['both']['preservation']=[{'Refl':{'U64':0}}];new=identity(entry)
root=Path(sys.argv[2]);store=Store.publish(root,[obj for key,obj in objects.items()if key!=old]+[entry]);request['representation']=new;request['knowledge']=store.bundle([new]);(root/'request.json').write_text(json.dumps(request,separators=(',',':')))
"#;

#[test]
#[ignore="explicit offline benchmark oracle; INK_GRAPH_REFERENCE_CONFIG supplies owned fixtures"]
fn acquire_graph_reference_histories(){
 use sha2::{Digest,Sha256};use std::collections::BTreeMap;
 let file=std::env::var("INK_GRAPH_REFERENCE_CONFIG").unwrap();let fixtures:Vec<Value>=serde_json::from_slice(&fs::read(file).unwrap()).unwrap();assert!(fixtures.len()<=32);
 for fixture in fixtures{
  let module=CheckedModule::from_source(parse(&fs::read_to_string(fixture["source"].as_str().unwrap()).unwrap()).unwrap()).unwrap();
  let bytes=fs::read(fixture["snapshot"].as_str().unwrap()).unwrap();let mut state=Runtime::restore_portable_checked(&module,&bytes).unwrap();
  let steps:Vec<Value>=serde_json::from_slice(&fs::read(fixture["trace"].as_str().unwrap()).unwrap()).unwrap();assert!(steps.len()<=500000);
  let mut saved=None;let mut cache=BTreeMap::<String,Value>::new();let mut digest=Sha256::new();let mut calls=0;
  for step in steps{
   match step["kind"].as_str().unwrap(){
    "call"=>{let name=step["name"].as_str().unwrap();let readonly=module.program().actions.iter().find(|a|a.name==name).unwrap().kind==verified_language::syntax::ActionKind::Query;
     // Repeated parameterless readonly results are reused only inside one
     // unchanged reference state epoch; execution under measurement still runs
     // every requested call. Mutations, rollback and restore clear this oracle.
     let reply=if readonly&&step["args"].as_array().is_some_and(|args|args.is_empty()){cache.entry(name.into()).or_insert_with(||state.invoke_json(name,&step["args"]).unwrap().json()).clone()}
      else{if !readonly{cache.clear();}state.invoke_json(name,&step["args"]).unwrap().json()};
     digest.update(serde_json::to_vec(&reply).unwrap());calls+=1;
    },
    "begin"=>{assert!(saved.is_none());saved=Some(state.checkpoint_portable().unwrap());},
    "rollback"=>{state=Runtime::restore_portable_checked(&module,&saved.take().unwrap()).unwrap();cache.clear();},
    "commit"=>{assert!(saved.take().is_some());},
    "restore"=>{let bytes=state.checkpoint_portable().unwrap();digest.update(&bytes);state=Runtime::restore_portable_checked(&module,&bytes).unwrap();cache.clear();},
    "ack"=>{state.acknowledge_through(u64::MAX,u64::MAX);cache.clear();},
    other=>panic!("reference operation {other}")
   }
  }
  assert!(saved.is_none());let snapshot=state.checkpoint_portable().unwrap();let final_sha=format!("{:x}",Sha256::digest(&snapshot));digest.update(&snapshot);
  let result=json!({"digest":format!("{:x}",digest.finalize()),"snapshot_sha256":final_sha,"calls":calls,"source":module.identity().unwrap()});
  fs::write(fixture["output"].as_str().unwrap(),serde_json::to_vec(&result).unwrap()).unwrap();
 }
}

const NATIVE:&str=r#"use ink_compiled_representation::State;use serde_json::{json,Value};
fn normal(value:&Value)->Value{match value{Value::Number(n)=>json!(n.to_string()),Value::Array(xs)=>Value::Array(xs.iter().map(normal).collect()),Value::Object(xs)=>Value::Object(xs.iter().map(|(k,v)|(k.clone(),normal(v))).collect()),_=>value.clone()}}
fn main(){let history:Vec<Value>=serde_json::from_slice(&std::fs::read(std::env::args().nth(1).unwrap()).unwrap()).unwrap();let mut state=State::new().unwrap();
for (index,step)in history.iter().enumerate(){assert_eq!(normal(&state.invoke_json(step["call"].as_str().unwrap(),&step["args"]).unwrap()),step["reply"],"reply {index}");let bytes:Vec<u8>=serde_json::from_value(step["snapshot"].clone()).unwrap();assert_eq!(state.checkpoint().unwrap(),bytes,"snapshot {index}");if index%17==0{state=State::restore(&bytes).unwrap();}}
let saved=state.checkpoint().unwrap();state.begin_transaction().unwrap();state.invoke_json("leftPut",&json!([77,{"amount":13,"channel":0,"enabled":true},false])).unwrap();state.invoke_json("rightPut",&json!([78,{"amount":17,"channel":0,"enabled":true},false])).unwrap();state.acknowledge_through(u64::MAX,u64::MAX);state.rollback_transaction();assert_eq!(state.checkpoint().unwrap(),saved);
}"#;

#[test]
fn singleton_similarity_and_lazy_or_dynamic_consumers_do_not_authorize_graphs(){
 let root=Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("build/composed-graph-negative-{}",std::process::id()));fs::create_dir_all(&root).unwrap();
 let original=include_str!("../examples/composed-word-graph.ink");
 let nonlinear=original.replace("sum(Left.values().filter(fn(r)=>r.enabled && r.channel==1).map(fn(r)=>r.amount))", "max_total(Left.values().filter(fn(r)=>r.enabled && r.channel==0))")+"\nfn max_total(xs:List<Row>)->u64{return foldr(xs,0,fn(r)=>fn(best)=>if best==0 {r.amount} else {if r.amount>best {r.amount} else {best}});}";
 assert_ne!(nonlinear,original);
 let branch=original.replace("return Summary{left:leftA+leftB,right:rightA+rightB,joined:leftA*rightA+leftB*rightB};", "return if leftA==0 {Summary{left:0,right:0,joined:0}} else {Summary{left:leftA+leftB,right:rightA+rightB,joined:leftA*rightA+leftB*rightB}};");
 let dynamic=format!("{original}\nquery dynamic(cut:u64)->u64 reads(leftA) {{return leftA+cut;}}");
 for (name,source,query) in [("nonlinear",nonlinear,"stats"),("branch",branch,"stats"),("dynamic",dynamic,"dynamic")]{
  let module=CheckedModule::from_source(parse(&source).unwrap()).unwrap();
  if name=="nonlinear"{
   let mut runtime=Runtime::from_checked(&module).unwrap();
   for (key,amount) in [(1,2),(2,3)]{runtime.invoke_json("leftPut",&json!([key,{"amount":amount,"channel":0,"enabled":true},false])).unwrap();}
   assert_eq!(runtime.invoke_json("stats",&json!([])).unwrap().json()["result"]["left"],8,"sum is 5 and nonlinear max is 3, despite equal singleton contributions");
  }
  let source_path=root.join(format!("{name}.ink"));fs::write(&source_path,source).unwrap();
  let output=Command::new("python3").args(["-m","producers.composed_graphs"]).arg(source_path).args(["--compiler",env!("CARGO_BIN_EXE_ink"),"--query",query,"-o"]).arg(root.join(name)).env("PYTHONPATH",Path::new(env!("CARGO_MANIFEST_DIR")).join("knowledge")).env("INK_COMPILER",env!("CARGO_BIN_EXE_ink")).output().unwrap();
  assert!(!output.status.success(),"{name} must retain ordinary execution: {}",String::from_utf8_lossy(&output.stdout));
 }
}
