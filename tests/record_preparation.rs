use serde_json::json;
use verified_language::{core::CheckedModule,stateful::Runtime,syntax};
#[path="support/parity.rs"]mod parity;
#[test]
fn prepared_record_bindings_preserve_hygiene_effects_raw_bits_owners_and_rollback(){
 let mut source=String::from("module prepared_record_bindings;\n");
 for i in 0..160{let suffix=if i%3==0{String::new()}else{"_record".into()};source.push_str(&format!("fn __ink_surface_{i}{suffix}()->u32{{return {i};}}\n"));}
 source.push_str(include_str!("fixtures/record-preparation.ink"));
 let module=CheckedModule::from_source(syntax::parse(&source).unwrap()).unwrap();
 let mut runtime=Runtime::from_checked(&module).unwrap();let mut steps=vec![];let mut expected=vec![];let mut last=vec![0x80000000u32,0x7fa12345];let mut sequence=vec![];
 for word in [0_u32,0x80000000,1,0x7f7fffff,0x7f800000,0xff800000,0x7fa12345,0xffc12345]{for reject in [false,true]{
  let before=runtime.checkpoint_portable().unwrap();let args=json!([{"F32Bits":word},reject]);let result=runtime.invoke_json("step",&args).unwrap();let snapshot=runtime.checkpoint_portable().unwrap();
  if reject{assert_eq!(before,snapshot);assert_eq!(result.result.json(),json!({"Err":"reject"}));assert!(result.json()["events"].as_array().unwrap().is_empty());}else{last=vec![word,word];sequence.extend([1_u32,2]);assert_eq!(result.result.json(),json!({"Ok":last}));assert_eq!(result.json()["events"].as_array().unwrap().iter().map(|event|event["value"].as_u64().unwrap()).collect::<Vec<_>>(),vec![1,2]);}
  steps.push(json!({"call":"step","args":args}));steps.push(json!({"restore":snapshot}));expected.push(json!({"reply":{"outcome":result.json()},"snapshot":snapshot}));
  runtime=Runtime::restore_portable_checked(&module,&snapshot).unwrap();
  for(name,want)in [("words",json!(last)),("order",json!(sequence)),("owners",json!([8,3]))]{
   let result=runtime.invoke_json(name,&json!([])).unwrap();assert_eq!(result.result.json(),want);let snapshot=runtime.checkpoint_portable().unwrap();
   steps.push(json!({"call":name,"args":[]}));steps.push(json!({"restore":snapshot}));expected.push(json!({"reply":{"outcome":result.json()},"snapshot":snapshot}));
   runtime=Runtime::restore_portable_checked(&module,&snapshot).unwrap();
  }
 }}
 assert_eq!(expected.len(),64);parity::conformance_checked("record-preparation",&module,&source,steps,expected);
}
