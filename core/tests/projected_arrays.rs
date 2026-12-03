use ink_core::{core::CheckedModule, eval, stateful::Runtime, syntax};
use serde_json::json;

#[test]
fn action_array_signatures_resolve_before_forward_calls() {
    let source="module signatures;
change call()->u32{return later(array<u32,2>([4,5])).at_or(1,0);}
change later(value:Array<u32,2>)->Array<u32,2>{return value;}";
    let module=CheckedModule::from_source(syntax::parse(source).unwrap()).unwrap();
    let mut runtime=Runtime::from_checked(&module).unwrap();
    assert_eq!(runtime.invoke_json("call",&json!([])).unwrap().result.json(),json!(5));
    let invalid=source.replace("change call()","query call()");
    assert!(syntax::parse(&invalid).and_then(CheckedModule::from_source).is_err());
}

#[test]
fn ordinary_record_fields_resolve_nested_array_aliases_before_methods() {
    let source = r#"module projected;
type Pair<T>=Array<T,2>;
record A{nested:Z,}
record Z{samples:Pair<f32>,}
fn observe()->List<u32>{
 let original=A{nested:Z{samples:array<f32,2>([-0.0,f32_from_bits(2141266757)])}};
 let changed=A{..original,nested:Z{samples:original.nested.samples.with(1,2.0)}};
 return [f32_bits(original.nested.samples.at_or(0,0.0)),
         f32_bits(original.nested.samples.at_or(1,0.0)),
         f32_bits(changed.nested.samples.at_or(1,0.0))];
}"#;
    let module = CheckedModule::from_source(syntax::parse(source).unwrap()).unwrap();
    let observed = eval::call(module.program(), "observe", vec![], &mut 100_000).unwrap();
    assert_eq!(observed.json(), json!([2147483648_u32, 2141266757_u32, 1073741824_u32]));
}

#[test]
fn projected_action_results_keep_actual_state_effects_checked() {
    let prefix = r#"module action_projection;
record Row{samples:Array<u32,2>,}
state Stored:Row=Row{samples:array<u32,2>([3,4])};
state Count:u32=0;
change replace()->Row reads(Stored,Count) writes(Stored,Count){
 Count=Count+1;Stored=Row{samples:array<u32,2>([8,Count])};return Stored;
}
change fallback()->u32 reads(Count) writes(Count){Count=Count+10;return 99;}
query read()->u32 reads(Stored){return Stored.samples.at_or(1,0);}
query count_calls()->u32 reads(Count){return Count;}
"#;
    let source = format!("{prefix}change outer()->u32 reads(Stored,Count) writes(Stored,Count){{return replace().samples.at_or(1,fallback());}}");
    let module = CheckedModule::from_source(syntax::parse(&source).unwrap()).unwrap();
    let actions=ink_core::action_ir::CheckedActions::elaborate(&module).unwrap();
    let effects=ink_core::effects::CheckedEffects::derive(&actions).unwrap();
    let summary=effects.action("outer").unwrap();
    for root in ["Stored","Count"] {
        assert!(summary.access.reads.contains(root));
        assert!(summary.access.writes.contains(root));
    }
    for call in ["replace","fallback"] {assert!(summary.access.calls.contains(call));}
    let wire=actions.bytes().unwrap();
    assert_eq!(ink_core::action_ir::CheckedActions::from_bytes(&module,&wire).unwrap().bytes().unwrap(),wire);
    let mut forged:serde_json::Value=serde_json::from_slice(&wire).unwrap();
    let node=forged["actions"].as_array_mut().unwrap().iter_mut()
        .flat_map(|body|body["nodes"].as_array_mut().unwrap())
        .find(|node|node["kind"]["Method"]["method"]=="at_or").unwrap();
    node["kind"]["Method"]["arguments"]=json!([]);
    assert!(ink_core::action_ir::CheckedActions::from_bytes(&module,&serde_json::to_vec(&forged).unwrap()).is_err());
    let mut runtime = Runtime::new(module.into_program()).unwrap();
    assert_eq!(runtime.invoke_json("read", &json!([])).unwrap().result.json(), json!(4));
    assert_eq!(runtime.invoke_json("outer", &json!([])).unwrap().result.json(), json!(1));
    assert_eq!(runtime.invoke_json("read", &json!([])).unwrap().result.json(), json!(1));
    assert_eq!(runtime.invoke_json("count_calls", &json!([])).unwrap().result.json(), json!(11));

    for invalid in [
        "query outer()->u32 reads(Stored,Count){return replace().samples.at_or(1,0);}",
        "change outer()->u32 reads(Stored,Count){return replace().samples.at_or(1,0);}",
        "fn outer()->u32{return Stored.samples.at_or(1,0);}",
        "query outer(index:Bool)->u32 reads(Stored){return Stored.samples.at_or(index,0);}",
    ] {
        let rejected = syntax::parse(&format!("{prefix}{invalid}"))
            .and_then(CheckedModule::from_source);
        assert!(rejected.is_err(), "type inference must not grant effects: {invalid}");
    }
}

#[test]
fn immutable_arrays_cannot_hide_owners_in_later_resolved_records() {
    for declarations in [
        "record A{cells:Array<Z,1>,}record Z{items:Buffer<u32>,}",
        "record A{items:Buffer<u32>,}record Z{cells:Array<A,1>,}",
    ] {
        let source = format!("module owned_array;{declarations}fn ordinary()->u32{{return 1;}}");
        let error = syntax::parse(&source).and_then(CheckedModule::from_source).err().unwrap();
        assert!(error.contains("immutable arrays cannot own temporary storage"), "{error}");
    }
}
