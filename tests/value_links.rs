use std::{fs,io::Write,process::Command};
use verified_language::{core::CheckedModule,javascript::{self,LinkInput},runtime,syntax,value_interfaces::{self,Endpoint}};

const COMMON:&str="refined record Rows{items:List<u32>,} invariant ordered(value.items);fn ordered(xs:List<u32>)->Bool{return foldr(xs.map_indexed(fn(i,x)=>i==0||xs.at_or(i-1,0)<=x),true,fn(x,acc)=>x&&acc);}";
fn module(name:&str,body:&str)->CheckedModule{
    CheckedModule::from_source(syntax::parse(&format!("module {name};{COMMON}{body}")).unwrap()).unwrap()
}
fn output(function:&str)->Endpoint{Endpoint{function:function.into(),parameter:None}}

#[test]
fn independent_three_library_links_reuse_established_facts_and_keep_failure_order(){
    let a=module("A","fn pass(value:Rows)->Rows{return value;}");
    let b=module("B","fn copy(value:Rows)->Rows{return value;}spec fn guarded(value:Rows,allowed:Bool)->u32 requires allowed;ensures result==value.items.at_or(0,0);implementation chosen for guarded{return value.items.at_or(0,0);}");
    let c=module("C","fn nth(index:u32,value:Rows)->u32{return value.items.at_or(index,0);}");
    let a_body=javascript::lower_library(&a,vec![]).unwrap();
    let b_body=javascript::lower_library(&b,vec![
        LinkInput{name:"copy".into(),witness:value_interfaces::check(&a,output("pass"),&b,"copy",0).unwrap(),source:a_body.clone()},
        LinkInput{name:"guarded".into(),witness:value_interfaces::check(&a,output("pass"),&b,"guarded",0).unwrap(),source:a_body.clone()},
    ]).unwrap();
    let c_body=javascript::lower_library(&c,vec![LinkInput{name:"nth".into(),witness:value_interfaces::check(&b,output("copy"),&c,"nth",1).unwrap(),source:b_body.clone()}]).unwrap();
    let root=std::env::temp_dir().join(format!("ink-value-links-{}",std::process::id()));
    let libraries=vec![("a".into(),a_body),("b".into(),b_body),("c".into(),c_body)];
    let manifest=runtime::emit_javascript_libraries(&libraries,&root).unwrap();
    assert_eq!(manifest["files"].as_array().unwrap().len(),3);
    // Count actual invocation bodies, not module/adapter construction. Each
    // generated module keeps its own implementation array and private counters.
    for (_,library) in &libraries{
        let mut file=fs::OpenOptions::new().append(true).open(root.join(library.filename())).unwrap();
        file.write_all(br#"
const guardCalls=new Map();for(const index of new Set([...__compiledEntries.values()].map(e=>e.precondition).filter(i=>i!==null))){const body=__implementations[index];__implementations[index]=(...args)=>{guardCalls.set(index,(guardCalls.get(index)||0)+1);return body(...args);};}
export const countGuards=name=>guardCalls.get(__compiledEntries.get(name).precondition)||0;
"#).unwrap();
    }
    fs::write(root.join("test.mjs"),r#"
import assert from 'node:assert/strict';import {libraries} from './entry.mjs';
const {a,b,c}=libraries,codec=a.compiledValues.pass.params[0];
const host={items:[1,3,5,7]},input=codec.capture(host);host.items.fill(0);
assert.equal(codec.isGuaranteed(input),false);
const value=a.callCompiled('pass',[input]);assert.equal(codec.isGuaranteed(value),true);
assert.equal(a.countGuards('pass'),1);
let savedC;
for(let i=0;i<8;i++){
 const copied=b.linkedValues.copy.call(value);
 assert.equal(b.compiledValues.copy.result.isGuaranteed(copied),true);
 const index=c.compiledValues.nth.params[0].capture(i%4);
 const result=c.linkedValues.nth.call(copied,[index]);
 assert.equal(c.compiledValues.nth.result.materialize(result),[1,3,5,7][i%4]);
 const importedC=c.linkedValues.nth.import(copied);
 if(savedC===undefined)savedC=importedC;else assert.equal(importedC,savedC,'private alias identity reuses conversion across fresh output handles');
}

assert.equal(b.countGuards('copy'),0);assert.equal(c.countGuards('nth'),0);
const imported=b.linkedValues.copy.import(value);assert.equal(imported,b.linkedValues.copy.import(value));
const detached=b.compiledValues.copy.params[0].materialize(imported);detached.items.fill(99);
assert.deepEqual(b.compiledValues.copy.params[0].materialize(imported),{items:[1,3,5,7]});
const yes=b.compiledValues.guarded.params[1].capture(true),no=b.compiledValues.guarded.params[1].capture(false);
for(let i=0;i<2;i++){
 assert.throws(()=>b.linkedValues.guarded.call(value,[no]),/precondition/);
 assert.equal(b.compiledValues.guarded.result.materialize(b.linkedValues.guarded.call(value,[yes])),1);
}
assert.equal(b.countGuards('guarded'),4);
// Metadata cannot establish an invariant or confer private membership.
assert.throws(()=>{a.metadata.core_sha256='0'.repeat(64)},TypeError);
const invalid=codec.capture({items:[3,1]});
for(let i=0;i<2;i++)assert.throws(()=>b.linkedValues.copy.call(invalid),/precondition/);
assert.equal(b.countGuards('copy'),2);assert.equal(codec.isGuaranteed(invalid),false);
assert.throws(()=>b.linkedValues.copy.call({guaranteed:true}),/owner mismatch/);
assert.throws(()=>b.linkedValues.copy.call(imported),/owner mismatch/);
assert.throws(()=>b.linkedValues.copy.call(new Proxy(value,{})),/owner mismatch/);
// Dynamic handles before a linked parameter are read/checked first.
const args=[];Object.defineProperty(args,0,{get(){throw Error('first dynamic argument')}});args.length=1;
assert.throws(()=>c.linkedValues.nth.call({},args),/first dynamic argument/);
// Retention exhaustion keeps ordinary fresh capture, with established facts.
for(let i=0;i<300;i++){
 const next=a.callCompiled('pass',[codec.capture({items:[i]})]);b.linkedValues.copy.import(next);
}
const last=a.callCompiled('pass',[codec.capture({items:[999]})]);
const first=b.linkedValues.copy.import(last),second=b.linkedValues.copy.import(last);
assert.notEqual(first,second);
assert.deepEqual(b.compiledValues.copy.params[0].materialize(second),{items:[999]});
assert.equal(b.compiledValues.copy.params[0].isGuaranteed(second),true);
assert.equal(b.linkedValues.copy.stats().admissions,256);
assert.ok(b.linkedValues.copy.stats().charged_bytes<=4194304);
b.linkedValues.copy.clear();assert.equal(b.linkedValues.copy.stats().admissions,0);
const fresh=b.linkedValues.copy.import(last);assert.equal(fresh,b.linkedValues.copy.import(last));
assert.notEqual(fresh,second);assert.deepEqual(b.compiledValues.copy.params[0].materialize(second),{items:[999]});
"#).unwrap();
    let result=Command::new("node").arg(root.join("test.mjs")).output().unwrap();
    assert!(result.status.success(),"{} (artifacts {})",String::from_utf8_lossy(&result.stderr),root.display());
    fs::remove_dir_all(root).unwrap();
}


#[test]
fn file_based_library_packets_bind_shared_imports_and_reject_context_changes(){
    let root=std::env::temp_dir().join(format!("ink-library-packet-{}",std::process::id()));fs::create_dir_all(&root).unwrap();
    fs::write(root.join("shared.ink"),format!("module shared;{COMMON}")).unwrap();
    fs::write(root.join("extra.ink"),"module extra;fn unused(x:u32)->u32{return x+1;}").unwrap();
    fs::write(root.join("a.ink"),"module a;import \"shared.ink\" as shared;fn pass(value:shared.Rows)->shared.Rows{return value;}").unwrap();
    fs::write(root.join("b.ink"),"module b;import \"extra.ink\" as extra;import \"shared.ink\" as shared;fn copy(value:shared.Rows)->shared.Rows{return value;}").unwrap();
    fs::write(root.join("libraries.json"),serde_json::to_vec(&serde_json::json!({"schema":1,"libraries":[{"name":"a","source":"a.ink"},{"name":"b","source":"b.ink"}],"links":[{"name":"from_a","source":"a","source_endpoint":{"function":"pass","parameter":null},"target":"b","target_function":"copy","target_parameter":0}]})).unwrap()).unwrap();
    let run=||Command::new(env!("CARGO_BIN_EXE_ink")).current_dir(&root).args(["build-libraries","libraries.json","-o","output"]).output().unwrap();
    let result=run();assert!(result.status.success(),"{}",String::from_utf8_lossy(&result.stderr));
    for extra in [vec!["--target","wasm"],vec!["--target","javascript","--target","javascript"],vec!["--unknown","yes"]]{
        let rejected=Command::new(env!("CARGO_BIN_EXE_ink")).current_dir(&root).args(["build-libraries","libraries.json","-o","rejected"]).args(extra).output().unwrap();
        assert!(!rejected.status.success());assert!(!root.join("rejected").exists());
    }
    fs::write(root.join("check.mjs"),r#"
import assert from 'node:assert/strict';import {libraries}from './output/entry.mjs';
const {a,b}=libraries,codec=a.compiledValues.pass.params[0];
const value=a.callCompiled('pass',[codec.capture({items:[1,2,2,7]})]);
const output=b.linkedValues.from_a.call(value);
assert.deepEqual(b.compiledValues.copy.result.materialize(output),{items:[1,2,2,7]});
assert.equal(b.compiledValues.copy.result.isGuaranteed(output),true);
"#).unwrap();
    let node=Command::new("node").arg(root.join("check.mjs")).output().unwrap();
    assert!(node.status.success(),"{}",String::from_utf8_lossy(&node.stderr));
    // The same field schema with a different predicate is a different policy.
    let changed=COMMON.replace("<=x","<x");
    fs::write(root.join("changed.ink"),format!("module shared;{changed}")).unwrap();
    fs::write(root.join("b.ink"),"module b;import \"changed.ink\" as shared;fn copy(value:shared.Rows)->shared.Rows{return value;}").unwrap();
    let rejected=run();assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("predicate/type closure mismatch"));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn cross_library_float_captures_preserve_payloads_signed_zero_and_rounding_order(){
    use verified_language::eval;
    let common="refined record Floats{items:List<f32>,marker:f32,} invariant length(value.items)>=0;";
    let checked=|name,body|CheckedModule::from_source(syntax::parse(&format!("module {name};{common}{body}")).unwrap()).unwrap();
    let a=checked("A","fn echo(value:Floats)->Floats{return value;}");
    let b=checked("B","fn echo(value:Floats)->Floats{return value;}fn numeric(value:Floats)->List<f32>{return value.items.map(fn(x)=>((x+1.0)-1.0)*0.5);}fn word(value:Floats,x:u32)->u32{return x+1;}");
    let input=serde_json::json!({"items":[-0.0,0.5,{"F32Bits":1},{"F32Bits":864026624},{"F32Bits":2141266757},{"F32Bits":4286653253u32},{"F32Bits":2139095040}],"marker":{"F32Bits":4286653253u32}});
    let function=b.program().functions.iter().find(|f|f.name=="numeric").unwrap();
    let argument=eval::Value::from_program_json(&input,&function.params[0].1,b.program()).unwrap();
    let eval::Value::List(expected)=eval::call_checked(&b,"numeric",vec![argument],&mut 1000000).unwrap() else{panic!("numeric result")};
    let expected=expected.into_iter().map(|v|if let eval::Value::F32(bits)=v{bits}else{panic!("f32 result")}).collect::<Vec<_>>();
    let a_body=javascript::lower_library(&a,vec![]).unwrap();
    let b_body=javascript::lower_library(&b,["echo","numeric","word"].into_iter().map(|name|LinkInput{name:name.into(),witness:value_interfaces::check(&a,output("echo"),&b,name,0).unwrap(),source:a_body.clone()}).collect()).unwrap();
    let root=std::env::temp_dir().join(format!("ink-float-links-{}",std::process::id()));
    runtime::emit_javascript_libraries(&[("a".into(),a_body),("b".into(),b_body)],&root).unwrap();
    fs::write(root.join("input.json"),serde_json::to_vec(&input).unwrap()).unwrap();
    fs::write(root.join("expected.json"),serde_json::to_vec(&expected).unwrap()).unwrap();
    fs::write(root.join("check.mjs"),r#"
import assert from 'node:assert/strict';import fs from 'node:fs';import {libraries}from './entry.mjs';
const {a,b}=libraries,input=JSON.parse(fs.readFileSync(new URL('./input.json',import.meta.url))),expected=JSON.parse(fs.readFileSync(new URL('./expected.json',import.meta.url)));
const view=new DataView(new ArrayBuffer(4)),bits=x=>{if(typeof x==='object')return x.F32Bits;view.setFloat32(0,x,true);return view.getUint32(0,true)};
let reads=0;const marker=input.marker;Object.defineProperty(input,'marker',{get(){reads++;return marker},enumerable:true});
const capture=a.compiledValues.echo.params[0].capture(input),value=a.callCompiled('echo',[capture]);
input.items.fill(123);
for(let i=0;i<5;i++){
 const echoed=b.compiledValues.echo.result.materialize(b.linkedValues.echo.call(value));
 assert.equal(bits(echoed.items[0]),2147483648);assert.equal(bits(echoed.items[4]),2141266757);assert.equal(bits(echoed.marker),4286653253);
 echoed.items.fill(9);echoed.marker=0;
 const result=b.compiledValues.numeric.result.materialize(b.linkedValues.numeric.call(value));
 assert.deepEqual(result.map(bits),expected);
 const x=b.compiledValues.word.params[1].capture(4294967295);
 assert.equal(b.compiledValues.word.result.materialize(b.linkedValues.word.call(value,[x])),0);
}
assert.equal(reads,1);
"#).unwrap();
    let result=Command::new("node").arg(root.join("check.mjs")).output().unwrap();
    assert!(result.status.success(),"{} (artifacts {})",String::from_utf8_lossy(&result.stderr),root.display());
    fs::remove_dir_all(root).unwrap();
}
