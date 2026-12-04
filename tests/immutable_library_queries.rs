use serde_json::json;
use verified_language::{core::CheckedModule,eval,modules,stateful::Runtime};
#[path="support/parity.rs"] mod parity;

#[test]
fn sorted_queries_match_independent_membership_and_generated_hosts(){
    let loaded=modules::load("examples/immutable-library-queries.ink").unwrap();
    let module=CheckedModule::from_source(loaded.program).unwrap();
    let program=module.program();
    let function=program.functions.iter().find(|f|f.name=="query").unwrap();
    let snapshot=Runtime::from_checked(&module).unwrap().checkpoint_portable().unwrap();
    let mut steps=vec![];let mut expected=vec![];
    for items in [vec![],vec![0u32],vec![u32::MAX],vec![0,0,3,3,7,u32::MAX],
        (0..257u32).map(|i|i/2*3).collect()] {
        for key in [0u32,1,3,7,192,384,u32::MAX-1,u32::MAX] {
            let args=json!([{"items":items},key]);
            let values=args.as_array().unwrap().iter().zip(&function.params)
                .map(|(value,(_,ty))|eval::Value::from_program_json(value,ty,program).unwrap()).collect();
            let result=eval::call(program,"query",values,&mut 10_000_000).unwrap();
            let want=json!(items.contains(&key));assert_eq!(result.json(),want);
            steps.push(json!({"pure":"query","args":args}));
            expected.push(json!({"reply":{"value":want},"snapshot":snapshot}));
        }
    }
    steps.push(json!({"pure":"numeric","args":[[0.0,0.5,1.0]],"expect_gpu":true}));
    expected.push(json!({"reply":{"value":[0.5,0.75,1.5]},"snapshot":snapshot}));
    let source=include_str!("../examples/immutable-library-queries.ink").replace("../knowledge/","../../knowledge/");
    parity::conformance_checked("immutable-library-queries",&module,&source,steps,expected);
}
