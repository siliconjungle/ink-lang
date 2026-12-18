use ink_core::{
    core::{CheckedModule, Type},
    eval::{self, Value},
    syntax::parse,
};
use serde_json::json;

#[test]
fn checked_context_keeps_numeric_widths_under_bindings_and_lambdas() {
    let module = CheckedModule::from_source(
        parse(
            r#"
        module Typed;
        record Pair { narrow:u32, wide:u64, }
        fn bump(x:u32)->u32 {return x+1;}
        fn example(input:List<u32>)->Pair {
            let wide:u64=4294967295;
            let narrow:u32=4294967295;
            let work:List<u32>=input.map(fn(x)=>choose(x==0,bump(narrow),x+1));
            let narrow=work.at_or(0,7);
            let wide=wide+1;
            return Pair{narrow:narrow,wide:wide};
        }
        fn option(x:u32)->Option<u32> {
            let result:Option<u32>=choose(x==1,None,Some(bump(x)));
            return result.map(fn(y)=>y+2);
        }
    "#,
        )
        .unwrap(),
    )
    .unwrap();
    for (xs, n) in [(vec![], 7), (vec![0], 0), (vec![1], 2), (vec![u32::MAX], 0)] {
        let inputs = vec![Value::List(xs.into_iter().map(Value::U32).collect())];
        let mut reference = 100_000;
        let mut checked = reference;
        let a = eval::call(module.program(), "example", inputs.clone(), &mut reference).unwrap();
        let b = eval::call_checked(&module, "example", inputs, &mut checked).unwrap();
        assert_eq!(a, b);
        assert_eq!(checked, reference);
        assert_eq!(a.json(), json!({"narrow":n,"wide":4294967296u64}));
    }
    for (n, expected) in [(1, json!({"None":null})), (u32::MAX, json!({"Some":2}))] {
        assert_eq!(
            eval::call_checked(&module, "option", vec![Value::U32(n)], &mut 10000)
                .unwrap()
                .json(),
            expected
        );
    }
}

#[test]
fn invalid_programs_arguments_and_exhausted_budgets_still_fail() {
    let mut program = parse("module Tests;fn plus(x:u32)->u32{return x+1;}").unwrap();
    let module = CheckedModule::from_source(program.clone()).unwrap();
    let call = |v, fuel: &mut u64| eval::call_checked(&module, "plus", vec![v], fuel);
    let mut fuel = 100;
    assert_eq!(
        call(Value::U32(u32::MAX), &mut fuel).unwrap(),
        Value::U32(0)
    );
    assert_eq!(fuel, 97);
    assert!(call(Value::U32(0), &mut 2).is_err());
    assert!(call(Value::U64(0), &mut 100).is_err());
    assert!(call(Value::Bool(true), &mut 100).is_err());
    program.functions[0].result = Type::Bool;
    assert!(eval::call(&program, "plus", vec![Value::U32(0)], &mut 100).is_err());
    assert!(CheckedModule::from_source(program).is_err());
}

#[test]
fn hardware_results_canonicalize_while_bit_transport_keeps_payloads() {
    for sign in [0, 1u32 << 31] {
        for payload in 1..=4096 {
            let bits = sign | 0x7f80_0000 | payload;
            let x = f32::from_bits(bits);
            assert_eq!(ink_core::logic::canonical_f32_bits(x.sqrt()), 0x7fc0_0000);
            assert_eq!(x.to_bits(), bits);
        }
    }
    for bits in [0, 1u32 << 31, 1, 0x7f80_0000, 0xff80_0000] {
        assert_eq!(
            ink_core::logic::canonical_f32_bits(f32::from_bits(bits)),
            bits
        );
    }
}
