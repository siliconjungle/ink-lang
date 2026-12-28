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
fn prepared_construction_retains_the_final_executable_size_bound(){
    let program=syntax::parse(&wide_source(2300)).unwrap();
    assert!(CheckedModule::from_source(program).is_ok());
    // The 8,192,000-step structural budget now admits 9,200 entries.
    // Repeat a real elaborated update so the test reaches the core limit
    // independently of the parser's surface budget. Each of the 43 copied
    // fields consumes at least five steps (label, projection and variable).
    let mut program=syntax::parse(&wide_source(1)).unwrap();
    let entry=program.functions[0].clone();
    for i in 1..39_000 {
        let mut f=entry.clone();
        f.name=format!("entry{i}");
        program.functions.push(f);
    }
    let error=CheckedModule::from_source(program).err().expect("oversized projected program");
    assert!(error.contains("executable core structure size limit exceeded"),"{error}");
}

#[test]
fn prepared_record_updates_preserve_order_scope_and_raw_values(){
    use ink_core::stateful::Runtime;
    let mut source=String::from("module prepared_records;\n");
    // Occupy exact prefixes and their underscore-delimited namespaces, including
    // adjacent serials. These declarations must never capture private binders.
    for i in 0..160 {
        let name=if i%3==0 {format!("__ink_surface_{i}")} else {format!("__ink_surface_{i}_record")};
        source.push_str(&format!("fn {name}()->u32{{return {i};}}\n"));
    }
    source.push_str(r#"
record Pair{left:f32,right:f32,}
state Calls:List<u32>=[];
change base()->Pair reads(Calls) writes(Calls){Calls=Calls.concat([1]);return Pair{left:-0.0,right:3.0};}
change replacement()->f32 reads(Calls) writes(Calls){Calls=Calls.concat([2]);return f32_from_bits(2141266757);}
change update()->Pair reads(Calls) writes(Calls){return Pair{..base(),right:replacement()};}
query order()->List<u32> reads(Calls){return Calls;}
fn nested(value:Pair)->Pair{let changed=Pair{..value,right:value.left};return Pair{..changed,left:changed.right};}
"#);
    let module=CheckedModule::from_source(syntax::parse(&source).unwrap()).unwrap();
    let mut runtime=Runtime::from_checked(&module).unwrap();
    let result=runtime.invoke_json("update",&json!([])).unwrap();
    assert_eq!(result.result.json(),json!({"left":0.0,"right":{"F32Bits":2141266757_u32}}));
    assert_eq!(runtime.invoke_json("order",&json!([])).unwrap().result.json(),json!([1,2]));
    let snapshot=runtime.checkpoint_portable().unwrap();
    let restored=Runtime::restore_portable_checked(&module,&snapshot).unwrap();
    assert_eq!(restored.checkpoint_portable().unwrap(),snapshot);
    let f=module.program().functions.iter().find(|f|f.name=="nested").unwrap();
    let value=eval::Value::from_program_json(&json!({"left":{"F32Bits":2147483648_u32},"right":1.0}),&f.params[0].1,module.program()).unwrap();
    let result=eval::call(module.program(),"nested",vec![value],&mut 100000).unwrap();
    // Scalar JSON intentionally loses the sign of zero. Observe the exact
    // stored words as well as the ordered action result above.
    match result {eval::Value::Record(_,fields)=>{
        for (_,field)in fields{assert_eq!(field,eval::Value::F32(2147483648));}
    },_=>panic!("record result")}
}

#[test]
fn preparation_does_not_admit_invalid_fields_or_affine_aliases(){
    for source in [
        "module bad;record P{a:u32,b:u32,}fn run(p:P)->P{return P{..p,a:true};}",
        "module bad;record P{a:u32,b:u32,}fn run(p:P)->P{return P{..p,a:1,a:2};}",
        "module bad;record P{a:u32,b:u32,}fn run(p:P)->P{return P{..p,unknown:1};}",
        "module bad;record P{a:u32,b:u32,}record Q{a:u32,b:u32,}fn run(p:Q)->P{return P{..p,a:1};}",
        "module bad;record P{a:u32,b:u32,}fn run(p:P)->P{return P{..missing,a:1};}",
        "module bad;record P{a:Buffer<u32>,b:Buffer<u32>,}fn run(p:P)->P{return P{..p,a:p.b};}",
        "module bad;record P{a:u32,b:u32,}state X:u32=0;change base()->P reads(X) writes(X){X=X+1;return P{a:X,b:X};}query run()->P reads(X){return P{..base(),a:1};}",
    ] {
        assert!(syntax::parse(source).and_then(CheckedModule::from_source).is_err(),"invalid update accepted: {source}");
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
