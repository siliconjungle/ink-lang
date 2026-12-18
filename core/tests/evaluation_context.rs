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

#[test]
fn exact_arguments_match_the_public_json_boundary_at_every_level() {
    use Value::*;
    let m = CheckedModule::from_source(
        parse(
            r#"
module Boundary;
record Row { ids:List<u64>, raw:i32, allowed:Bool, }
record Dataset { key:u32, rows:List<Row>, }
fn same(table:Dataset)->Dataset {return table;}
fn bits(x:List<f32>)->List<f32> {return x;}
"#,
        )
        .unwrap(),
    )
    .unwrap();
    let row = Record(
        "Row".into(),
        [
            ("ids".into(), List(vec![U64(0), U64(u64::MAX)])),
            ("raw".into(), I32(i32::MIN)),
            ("allowed".into(), Bool(true)),
        ]
        .into(),
    );
    let table = |rows| {
        Record(
            "Dataset".into(),
            [("key".into(), U32(u32::MAX)), ("rows".into(), List(rows))].into(),
        )
    };
    let exact = table(vec![row.clone(), row.clone()]);
    let roundtrip =
        |v: &Value| Value::from_program_json(&v.json(), &Type::Named("Dataset".into()), m.program());
    let call = |v: Value| eval::call_checked(&m, "same", vec![v], &mut 1000);
    for v in [exact, table(vec![])] {
        assert_eq!(roundtrip(&v).unwrap(), v);
        assert_eq!(call(v.clone()).unwrap(), v);
    }
    let Record(_, fields) = row.clone() else {
        unreachable!()
    };
    let mut malformed = vec![Record("Other".into(), fields.clone())];
    for (key, value) in [
        ("ids", Some(List(vec![U32(0)]))),
        ("raw", Some(U32(1))),
        ("allowed", Some(U32(1))),
        ("raw", None),
        ("extra", Some(U32(0))),
    ] {
        let mut copy = fields.clone();
        if let Some(v) = value {
            copy.insert(key.into(), v);
        } else {
            copy.remove(key);
        }
        malformed.push(Record("Row".into(), copy));
    }
    for bad in malformed {
        let v = table(vec![row.clone(), bad]);
        assert_ne!(roundtrip(&v).as_ref().ok(), Some(&v));
        assert!(call(v).is_err());
    }
    let floats = List(vec![F32(1 << 31), F32(0x7fc0_0123), F32(u32::MAX)]);
    assert_eq!(
        eval::call_checked(&m, "bits", vec![floats.clone()], &mut 1000).unwrap(),
        floats
    );
}
