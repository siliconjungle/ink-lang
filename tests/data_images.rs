use std::{fs, process::Command};
use verified_language::{analysis, core::{CheckedModule, Expr}, data_images::{self, Request}, javascript, runtime, syntax};

fn module(source: &str) -> CheckedModule {
    CheckedModule::from_source(syntax::parse(source).unwrap()).unwrap()
}

#[test]
fn checked_images_preserve_the_complete_public_interface_and_fresh_destination_results() {
    let source = module("module image;record Row{value:u32,ignored:u32,} fn asset(flag:Bool)->List<u32>{return if flag {[4294967295,0,1]} else {[]};} fn peek(r:Row)->u32{return r.value+r.value;} fn other()->List<u32>{return [4294967295,0,1];}");
    let function = source.program().functions.iter().find(|f|f.name=="asset").unwrap();
    let paths = analysis::paths(&function.body);
    let mut path = None;
    analysis::walk(&function.body, |expression| {
        if matches!(expression, Expr::Call(n, xs) if n == "list" && xs.len() == 3) {
            path = Some(paths[&(expression as *const Expr as usize)].clone());
        }
    });
    let generator = module("module generator;fn make()->List<u32>{return [4294967295,4294967295+1,4294967295+2];}");
    let other = data_images::subjects(&source).unwrap().into_iter().find(|s|s.function=="other").unwrap();
    let images = data_images::check(&source, vec![
        Request { function: "asset".into(), path:path.unwrap(), generator:generator.clone(), entry:"make".into() },
        Request { function: "other".into(), path:other.path, generator, entry:"make".into() },
    ], 10000).unwrap();
    let baseline = javascript::lower(&source).unwrap();
    let directory = std::env::temp_dir().join(format!("ink-data-images-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    fs::create_dir(&directory).unwrap();
    fs::write(directory.join("baseline.mjs"),baseline.javascript).unwrap();
    let (emission, receipt) = runtime::emit_javascript_data_images(&source,&images,&directory.join("program.mjs")).unwrap();
    let mut original = baseline.manifest;
    let mut selected = emission.manifest;
    original.as_object_mut().unwrap().remove("javascript_sha256");
    selected.as_object_mut().unwrap().remove("javascript_sha256");
    assert_eq!(original,selected,"logical metadata must remain unchanged");
    assert_eq!(receipt["providers"].as_array().unwrap().len(),2);
    let script = r#"
import assert from 'node:assert/strict';
import * as b from './baseline.mjs';
import * as m from './program.mjs';
assert.deepEqual(Object.keys(m).sort(),Object.keys(b).sort());
assert.deepEqual(m.metadata,b.metadata);
const other=m.functions.other();other.fill(7);
assert.deepEqual(m.functions.other(),[4294967295,0,1]);
for(const flag of [false,true,true,false,true]) {
 const expected=flag?[4294967295,0,1]:[];
 assert.deepEqual(m.call('asset',[flag]),expected);
 assert.deepEqual(m.callOwned('asset',[flag]),expected);
 const first=m.functions.asset(flag);if(first.length)first.fill(9);
 assert.deepEqual(m.functions.asset(flag),expected);
 const destination=[123,123,123,456];
 assert.equal(m.callInto('asset',[flag],destination),expected.length);
 assert.deepEqual(destination,flag?[4294967295,0,1,456]:[123,123,123,456]);
}
for(const x of [m,b]) {
 let reads=0;
 assert.equal(x.functions.peek({get value(){reads++;return 7},get ignored(){throw Error('unused getter')}}),14);
 assert.equal(reads,2);
}
"#;
    fs::write(directory.join("check.mjs"),script).unwrap();
    let result = Command::new("node").arg(directory.join("check.mjs")).output().unwrap();
    assert!(result.status.success(),"{} (artifacts: {})",String::from_utf8_lossy(&result.stderr),directory.display());
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn cli_replays_packets_and_rejects_changed_generator_values_or_unsupported_targets() {
    let directory = std::env::temp_dir().join(format!("ink-data-image-packet-{}",std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    fs::write(directory.join("source.ink"),"module image;fn asset()->List<u32>{return [4294967295,0,1];}").unwrap();
    fs::write(directory.join("generator.ink"),"module generator;fn make()->List<u32>{return [4294967295,0,1];}").unwrap();
    // Return elaborates to a list directly for this closed straight-line body.
    let checked = module("module image;fn asset()->List<u32>{return [4294967295,0,1];}");
    let paths = analysis::paths(&checked.program().functions[0].body);
    let mut path = None;
    analysis::walk(&checked.program().functions[0].body, |e| {
        if matches!(e,Expr::Call(n,_) if n=="list") {path=Some(paths[&(e as *const Expr as usize)].clone());}
    });
    fs::write(directory.join("images.json"),serde_json::to_vec(&serde_json::json!({"schema":1,"checking_fuel":10000,"images":[{"function":"asset","path":path.unwrap(),"generator_source":"generator.ink","entry":"make"}]})).unwrap()).unwrap();
    let run = |target| Command::new(env!("CARGO_BIN_EXE_ink")).current_dir(&directory)
        .args(["build","source.ink","--target",target,"--data-images","images.json","-o","output/program.mjs"]).output().unwrap();
    let success = run("javascript");
    assert!(success.status.success(),"{}",String::from_utf8_lossy(&success.stderr));
    let receipt:serde_json::Value=serde_json::from_slice(&fs::read(directory.join("output/program.mjs.plan.json")).unwrap()).unwrap();
    for file in receipt["data_images"]["providers"].as_array().unwrap() {
        assert!(directory.join("output").join(file["path"].as_str().unwrap()).is_file());
    }
    let parsed = Command::new(env!("CARGO_BIN_EXE_ink"))
        .current_dir(&directory)
        .args(["build", "source.ink", "--target", "javascript", "--js-metadata", "parsed", "--data-images", "images.json", "-o", "output/parsed.mjs"])
        .output().unwrap();
    assert!(parsed.status.success(), "{}", String::from_utf8_lossy(&parsed.stderr));
    let packed: serde_json::Value = serde_json::from_slice(&fs::read(directory.join("output/parsed.mjs.plan.json")).unwrap()).unwrap();
    for provider in packed["data_images"]["providers"].as_array().unwrap() {
        let path = provider["path"].as_str().unwrap();
        assert!(receipt["data_images"]["providers"].as_array().unwrap().iter().all(|plain| plain["path"] != path));
        if path.ends_with(".mjs") {
            assert!(fs::read_to_string(directory.join("output").join(path)).unwrap().contains("export const metadata = JSON.parse('"));
        }
    }
    let check = Command::new("node").current_dir(directory.join("output")).args(["--input-type=module", "-e",
        "import assert from 'node:assert/strict';import * as a from './program.mjs';import * as b from './parsed.mjs';assert.deepEqual(a.functions.asset(),b.functions.asset());assert.deepEqual(a.metadata,b.metadata);"
    ]).output().unwrap();
    assert!(check.status.success(), "{}", String::from_utf8_lossy(&check.stderr));
    fs::write(directory.join("generator.ink"),"module generator;fn make()->List<u32>{return [4294967295,0,2];}").unwrap();
    let wrong = run("javascript");
    assert!(!wrong.status.success());
    assert!(String::from_utf8_lossy(&wrong.stderr).contains("complete value mismatch"));
    let unsupported=run("rust");
    assert!(!unsupported.status.success());
    assert!(String::from_utf8_lossy(&unsupported.stderr).contains("--data-images requires"));
    fs::remove_dir_all(directory).unwrap();
}
