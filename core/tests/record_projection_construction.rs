use ink_core::{core::CheckedModule,eval,syntax};
use serde_json::json;

fn wide_source(count:usize)->String {
    let mut source=String::from("module wide_record_updates;record Wide{");
    for i in 0..44 {source.push_str(&format!("f{i}:u32,"));}
    source.push_str("}\n");
    for i in 0..count {
        source.push_str(&format!("fn entry{i}(x:Wide)->Wide{{return Wide{{..x,f0:x.f0+1}};}}\n"));
    }
    source
}

#[test]
fn complete_wide_record_program_fits_without_revisiting_generated_projections(){
    for count in [2000,2100] {
    let module=CheckedModule::from_source(syntax::parse(&wide_source(count)).unwrap()).unwrap();
    assert_eq!(module.program().functions.len(),count);
    let bytes=module.bytes().unwrap();
    let restored=CheckedModule::from_bytes(&bytes).unwrap();
    assert_eq!(restored.bytes().unwrap(),bytes);
    let input=json!((0..44).map(|i|(format!("f{i}"),json!(i))).collect::<serde_json::Map<_,_>>());
    for name in ["entry0".to_string(),format!("entry{}",count-1)] {
        let f=module.program().functions.iter().find(|f|f.name==name).unwrap();
        let value=eval::Value::from_program_json(&input,&f.params[0].1,module.program()).unwrap();
        let result=eval::call(module.program(),&name,vec![value],&mut 1000000).unwrap().json();
        let mut expected=input.clone();expected["f0"]=json!(1);assert_eq!(result,expected);
    }
    }
}

#[test]
fn constructing_projections_retains_the_surface_nesting_bound(){
    let mut source=String::from("module deep_record_update;record Wide{");
    for i in 0..64 {source.push_str(&format!("f{i}:u32,"));}
    source.push_str("}fn changed(x:Wide)->Wide{return Wide{..x,");
    for i in 0..64 {source.push_str(&format!("f{i}:{i},"));}
    source.push_str("};}");
    let error=syntax::parse(&source).unwrap_err();
    assert!(error.contains("surface elaboration budget exceeded")&&error.contains("depth 65"),"{error}");
}
