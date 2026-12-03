use ink_core::{core::CheckedModule,syntax};
use sha2::{Digest,Sha256};
use std::{fs,time::Instant};
fn main(){let file=std::env::args().nth(1).expect("source");let source=fs::read_to_string(file).unwrap();let source_hash=format!("{:x}",Sha256::digest(source.as_bytes()));let start=Instant::now();
let result=syntax::parse(&source).and_then(CheckedModule::from_source).and_then(|module|module.bytes());let elapsed=start.elapsed().as_nanos();
let report=match result{Ok(bytes)=>{let module=CheckedModule::from_bytes(&bytes).unwrap();assert_eq!(module.bytes().unwrap(),bytes);serde_json::json!({"status":"checked","core_sha256":format!("{:x}",Sha256::digest(&bytes)),"core_bytes":bytes.len(),"functions":module.program().functions.len()})},Err(error)=>serde_json::json!({"status":"rejected","error":error})};
println!("{}",serde_json::json!({"elapsed_ns":elapsed,"source_sha256":source_hash,"result":report,"scope":"source parse/elaboration/check/serialization only; file IO, roundtrip verification, Cargo and dependency preparation excluded; fixed default resource limits"}));}
