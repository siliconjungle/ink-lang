use verified_language::{core::CheckedModule,planning,syntax};
use verified_language::runtime::ComputeLimits;
use serde_json::{json,Value};
use std::{fs,path::Path,process::Command};
fn source(mixed:bool)->String {
 let mut s=String::from("module DistributionCapacity;fn leaf(x:f32)->f32{let y=x*1.25;return y+0.5;}");let mut previous="leaf".to_string();
 for i in 0..6{let name=format!("layer{i}");s+=&format!("fn {name}(x:f32)->f32{{return {previous}({previous}(x));}}");previous=name;}
 if mixed{s+="state Count:u32=0;change tick()->u32 reads(Count) writes(Count){Count=Count+1;return Count;}";}s
}
fn manifest(p:&Path)->Value{serde_json::from_slice(&fs::read(p.join("manifest.json")).unwrap()).unwrap()}
fn assert_artifact(p:&Path, bounded:bool) {
 let m=manifest(p);let parts=if m["runtime_abi"]=="ink-module-v1"{m["functions"].as_array().unwrap().iter().filter_map(|f|f["bundle"].as_str()).map(|s|p.join(s)).collect::<Vec<_>>()}else{vec![p.to_path_buf()]};
 let mut found=false;
 for part in parts {
  let m=manifest(&part);
  if m["runtime_abi"]=="ink-packed-pipeline-v2"{assert!(part.join("pipeline-selection.mjs").is_file());assert_eq!(m["pipeline_planner_sha256"].as_str().unwrap().len(),64);}
  if let Some(f)=m["functions"].as_array().unwrap().iter().find(|f|f["name"]=="layer5") {
   let count=f["graph"]["nodes"].as_array().unwrap().len();assert_eq!(count>1,bounded);found=true;
  }
 }
 assert!(found);
}
#[test]
fn capacity_facade_installs_the_planner_in_all_complete_module_parts() {
 let root=std::env::temp_dir().join(format!("ink-distribution-capacity-{}",std::process::id()));
 for mixed in [false,true]{
  let m=CheckedModule::from_source(syntax::parse(&source(mixed)).unwrap()).unwrap();let dir=root.join(mixed.to_string());
  verified_language::runtime::emit_gpu_with_limits(m.program(),&dir,ComputeLimits{max_grouped_scalar_float_ops:Some(64)}).unwrap();assert_artifact(&dir,true);
 }
 fs::remove_dir_all(root).unwrap();
}
#[test]
fn cli_checked_compilation_forwards_capacity_and_preserves_proof_package() {
 let root=std::env::temp_dir().join(format!("ink-cli-capacity-{}",std::process::id()));fs::create_dir_all(&root).unwrap();
 for mixed in [false,true] {
  let m=CheckedModule::from_source(syntax::parse(&source(mixed)).unwrap()).unwrap();
  let core=root.join(format!("{mixed}.core.json"));fs::write(&core,m.bytes().unwrap()).unwrap();
  let package=json!({"schema":1,"semantics":planning::SEMANTICS,"input_core_sha256":m.identity().unwrap(),"steps":[]});
  let plan=root.join(format!("{mixed}.plan.json"));fs::write(&plan,serde_json::to_vec(&package).unwrap()).unwrap();
  for cap in [None,Some("64")] {
   let out=root.join(format!("{mixed}-{}",cap.unwrap_or("default")));
   let mut cmd=Command::new(env!("CARGO_BIN_EXE_ink"));cmd.arg("compile").arg(&core).args(["--core","--plan"]).arg(&plan).args(["--target","webgpu","-o"]).arg(&out);
   if let Some(cap)=cap{cmd.args(["--gpu-max-grouped-scalar-float-ops",cap]);}
   let result=cmd.output().unwrap();assert!(result.status.success(),"{}",String::from_utf8_lossy(&result.stderr));assert_artifact(&out,cap.is_some());
   let unchanged:Value=serde_json::from_slice(&fs::read(out.with_extension("plan.json")).unwrap()).unwrap();assert_eq!(unchanged,package);
  }
 }
 fs::remove_dir_all(root).unwrap();
}
#[test]
fn cli_rejects_invalid_or_unconsumed_capacity_before_reading_source() {
 let exe=env!("CARGO_BIN_EXE_ink");let flag="--gpu-max-grouped-scalar-float-ops";
 for value in ["0","-1","+64","1.5","184467440737095516160",""] {
  let output=Command::new(exe).args(["build","missing.ink","--target","webgpu",flag,value,"-o","unused"]).output().unwrap();assert!(!output.status.success());let error=String::from_utf8_lossy(&output.stderr);assert!(error.contains("positive")||error.contains("range"),"{value}: {error}");
 }
 for args in [vec!["build","missing.ink","--target","rust",flag,"64"],vec!["compile","missing.ink","--target","webgpu",flag,"64"],vec!["build-model","missing.ink","--target","rust",flag,"64"],vec!["build","missing.ink","--target","webgpu",flag,"64",flag,"128"]] {
  let output=Command::new(exe).args(args).output().unwrap();assert!(!output.status.success());let error=String::from_utf8_lossy(&output.stderr);assert!(error.contains("requires build")||error.contains("duplicate"),"{error}");
 }
 let output=Command::new(exe).args(["build","missing.ink","--target","webgpu",flag]).output().unwrap();assert!(!output.status.success());assert!(String::from_utf8_lossy(&output.stderr).contains("missing value"));
}
#[test]
fn library_compile_options_reject_cpu_targets_without_writing_outputs() {
 let m=CheckedModule::from_source(syntax::parse("module CpuTarget;fn f(x:u32)->u32{return x+1;}").unwrap()).unwrap();
 let plan=planning::check(&m,&planning::Package{schema:1,semantics:planning::SEMANTICS.into(),input_core_sha256:m.identity().unwrap(),steps:vec![]}).unwrap();
 let out=std::env::temp_dir().join(format!("ink-rejected-cpu-capacity-{}",std::process::id()));assert!(!out.exists());
 let e=verified_language::compiled_plans::emit_with_limits(&plan,"rust",&out,ComputeLimits{max_grouped_scalar_float_ops:Some(64)}).unwrap_err();assert!(e.contains("GPU compile limits"));assert!(!out.exists());
}

#[test]
fn trained_artifact_forwards_and_verifies_capacity_through_its_child_compiler() {
 let root=std::env::temp_dir().join(format!("ink-trained-capacity-{}",std::process::id()));fs::create_dir_all(&root).unwrap();
 let src=root.join("model.ink");
 let mut code=source(false);code+="trainable state Weight:f32=1.0;learn change set(value:f32)->Unit writes(Weight){Weight=value;return ();}query weight()->f32 reads(Weight){return Weight;}";fs::write(&src,code).unwrap();
 let trace=root.join("trace.json");fs::write(&trace,serde_json::to_vec(&json!({"schema":1,"epochs":1,"observations":[{"call":"set","args":[1.25]}]})).unwrap()).unwrap();
 let out=root.join("artifact");let exe=env!("CARGO_BIN_EXE_ink");
 let cargo=std::env::var("INK_CARGO").unwrap_or_else(|_|env!("CARGO").into());
 let result=Command::new(exe).arg("build-model").arg(&src).arg(&trace).args(["--target","webgpu","--gpu-max-grouped-scalar-float-ops","64","--cargo"]).arg(cargo).arg("-o").arg(&out).output().unwrap();
 assert!(result.status.success(),"{}",String::from_utf8_lossy(&result.stderr));assert_artifact(&out.join("program"),true);
 let manifest:Value=serde_json::from_slice(&fs::read(out.join("artifact.json")).unwrap()).unwrap();assert_eq!(manifest["gpu_compile_limits"],json!({"max_grouped_scalar_float_ops":64}));
 let verify=Command::new(exe).arg("verify-model").arg(&out).arg("--replay").output().unwrap();assert!(verify.status.success(),"{}",String::from_utf8_lossy(&verify.stderr));
 fs::remove_dir_all(root).unwrap();
}

#[test]
fn cli_initialized_plan_propagates_capacity_through_complete_module() {
 let root=std::env::temp_dir().join(format!("ink-initialized-capacity-{}",std::process::id()));fs::create_dir_all(&root).unwrap();
 let m=CheckedModule::from_source(syntax::parse(&source(true)).unwrap()).unwrap();
 let input=root.join("input.core.json");fs::write(&input,m.bytes().unwrap()).unwrap();
 let package=json!({"schema":1,"semantics":planning::SEMANTICS,"input_core_sha256":m.identity().unwrap(),"steps":[]});
 let plan=root.join("plan.json");fs::write(&plan,serde_json::to_vec(&package).unwrap()).unwrap();
 let seed=root.join("initial.snapshot");fs::write(&seed,verified_language::stateful::Runtime::from_checked(&m).unwrap().checkpoint_portable().unwrap()).unwrap();
 let out=root.join("program");let cargo=std::env::var("INK_CARGO").unwrap_or_else(|_|env!("CARGO").into());
 let result=Command::new(env!("CARGO_BIN_EXE_ink")).arg("build").arg(&input).args(["--core","--plan"]).arg(&plan).arg("--initial-state").arg(&seed).args(["--target","webgpu","--gpu-max-grouped-scalar-float-ops","64","--cargo"]).arg(cargo).arg("-o").arg(&out).env("INK_COMPILED_TARGET_DIR",root.join("compile-cache")).output().unwrap();
 assert!(result.status.success(),"{}",String::from_utf8_lossy(&result.stderr));assert_artifact(&out,true);
 let binding:Value=serde_json::from_slice(&fs::read(out.join("plan.json")).unwrap()).unwrap();assert_eq!(binding["compiled_plan"],package);assert_eq!(binding["gpu_compile_limits"],json!({"max_grouped_scalar_float_ops":64}));
 fs::remove_dir_all(root).unwrap();
}
