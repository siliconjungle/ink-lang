use serde_json::{json, Value};
use verified_language::{core::CheckedModule, eval, modules, stateful::Runtime};
#[path = "support/parity.rs"]
mod parity;

#[test]
fn exact_recipes_errors_and_limits_match_reference_and_generated_hosts() {
    let loaded = modules::load("examples/procedural-assets.ink").unwrap();
    let module = CheckedModule::from_source(loaded.program).unwrap();
    let program = module.program();
    let function = program.functions.iter().find(|f| f.name == "decode").unwrap();
    let verified_language::syntax::Type::Result(_, error) = &function.result else {panic!("decoder result")};
    let verified_language::syntax::Type::Named(error_type) = error.as_ref() else {panic!("nominal decode error")};
    let invalid = json!({"Err":format!("{error_type}.Invalid")});
    let limit = json!({"Err":format!("{error_type}.Limit")});
    let snapshot = Runtime::from_checked(&module).unwrap().checkpoint_portable().unwrap();
    let mut steps = Vec::new();
    let mut expected = Vec::new();
    let mut push = |recipe: Vec<u32>, maximum: u32, want: Value| {
        let args = json!([recipe, maximum]);
        let values = args.as_array().unwrap().iter().zip(&function.params)
            .map(|(v, (_, t))| eval::Value::from_program_json(v, t, program).unwrap()).collect();
        let result = eval::call(program, "decode", values, &mut 10_000_000).unwrap();
        assert_eq!(result.json(), want, "recipe={recipe:?}");
        steps.push(json!({"pure":"decode","args":args}));
        expected.push(json!({"reply":{"value":want},"snapshot":snapshot}));
    };
    for count in [0u32, 1, 7, 97] {
        let affine: Vec<u32> = (0..count).map(|i| (u32::MAX - 8).wrapping_add(13u32.wrapping_mul(i))).collect();
        push(vec![1, count, u32::MAX - 8, 13], count, json!({"Ok":affine}));
        let mut value = 7u32;
        let recurrence: Vec<u32> = (0..count).map(|_| {let old=value;value=value.wrapping_mul(1664525).wrapping_add(1013904223);old}).collect();
        push(vec![2, count, 7, 1664525, 1013904223], count, json!({"Ok":recurrence}));
        value = 0x12345678;
        let shifted: Vec<u32> = (0..count).map(|_| {let old=value;value^=value<<13;value^=value>>17;value^=value<<5;old}).collect();
        push(vec![3, count, 0x12345678, 13, 17, 5], count, json!({"Ok":shifted}));
        let period = [0u32, u32::MAX, 17, 0x80000000];
        let periodic: Vec<_> = (0..count).map(|i|period[i as usize % period.len()]).collect();
        push(vec![4, count, 4, 0, u32::MAX, 17, 0x80000000], count, json!({"Ok":periodic}));
        let mut raw=vec![0,count];raw.extend(affine.clone());
        push(raw,count,json!({"Ok":affine}));
    }
    let large:Vec<u32>=(0..65537u32).map(|i|(u32::MAX-8).wrapping_add(13u32.wrapping_mul(i))).collect();
    push(vec![1,65537,u32::MAX-8,13],65537,json!({"Ok":large}));
    // Independent error constructors use the checked module's nominal type name.
    for recipe in [vec![], vec![0], vec![0,2,7], vec![1,1,0], vec![2,1,0,1],
                   vec![3,1,0,0,17,5], vec![3,1,0,13,32,5], vec![4,1,0,7], vec![99,0]] {
        push(recipe,100,invalid.clone());
    }
    push(vec![1,11,0,1],10,limit.clone());
    push(vec![1,1048577,0,1],u32::MAX,limit);
    steps.push(json!({"pure":"numeric","args":[[0.0,0.5,1.0]],"expect_gpu":true}));
    expected.push(json!({"reply":{"value":[0.5,0.75,1.5]},"snapshot":snapshot}));
    let source = include_str!("../examples/procedural-assets.ink").replace("../knowledge/", "../../knowledge/");
    parity::conformance_checked("procedural-assets",&module,&source,steps,expected);
}
