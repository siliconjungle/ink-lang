use ink_core::{
    core::{CheckedModule, Expr, Type, MAX_EXPRESSION_DEPTH as DEPTH},
    eval::{call_checked, Value},
    syntax,
};

#[test]
fn ordinary_sums_round_trip_at_the_limit_and_reject_one_more_term() {
    let series = |n| {
        let source = format!(
            "module Sum; fn total(start:u32)->u32{{return start{};}}",
            "+1".repeat(n)
        );
        CheckedModule::from_source(syntax::parse(&source).unwrap())
    };
    let module = series(DEPTH).unwrap();
    let bytes = module.bytes().unwrap();
    let recovered = CheckedModule::from_bytes(&bytes).unwrap();
    assert_eq!(recovered.bytes().unwrap(), bytes);
    assert_eq!(recovered.json().unwrap(), module.json().unwrap());
    assert_eq!(
        call_checked(&recovered, "total", vec![Value::U32(u32::MAX)], &mut 10000).unwrap(),
        Value::U32(DEPTH as u32 - 1),
    );
    let error = series(DEPTH + 1).err().unwrap();
    assert!(
        error.contains("nesting limit exceeded in function total"),
        "{error}"
    );
}

#[test]
fn all_record_edges_fit_the_executable_json_envelope() {
    let mut program = syntax::parse("module Deep; fn build()->u32{return 7;}").unwrap();
    let mut value = Expr::Num(7);
    let mut ty = Type::U32;
    for i in 0..DEPTH {
        let name = format!("Layer{i}");
        program
            .records
            .insert(name.clone(), vec![("next".into(), ty)]);
        ty = Type::Named(name.clone());
        value = Expr::Record(name, vec![("next".into(), value)]);
    }
    program.functions[0].body = value;
    program.functions[0].result = ty;
    let module = CheckedModule::from_source(program).unwrap();
    let mut bytes = module.bytes().unwrap();
    let recovered = CheckedModule::from_bytes(&bytes).unwrap();
    assert_eq!(recovered.identity().unwrap(), module.identity().unwrap());
    assert_eq!(recovered.bytes().unwrap(), bytes);
    assert_eq!(recovered.json().unwrap(), module.json().unwrap());
    bytes.push(b'0');
    assert!(CheckedModule::from_bytes(&bytes).is_err());
    let excessive = vec![b'['; 4 * DEPTH + 17];
    assert!(CheckedModule::from_bytes(&excessive)
        .err()
        .unwrap()
        .contains("depth"));
}

#[test]
fn a_local_record_and_builtin_constructor_can_share_a_name() {
    let program = syntax::parse(
        r#"
        module Responses;
        record Result {code:u32,}
        fn make(n:u32)->Result {return Result{code:n};}
        fn wrapped(n:u32)->Result<Result,String> {return Ok(make(n));}
        fn fetch(n:u32)->u32 {return wrapped(n).fold(fn(row)=>row.code,fn(err)=>0);}
    "#,
    )
    .unwrap();
    let module = CheckedModule::from_source(program).unwrap();
    assert_eq!(
        call_checked(&module, "fetch", vec![Value::U32(37)], &mut 10000).unwrap(),
        Value::U32(37)
    );
    assert!(syntax::parse("module Bad;fn bad()->Result{return 0;}").is_err());
}

#[test]
fn raising_expression_depth_preserves_schema_depth_checks() {
    let mut program = syntax::parse("module Types;fn run()->u32{return 1;}").unwrap();
    let deep = (0..33).fold(Type::U32, |t, _| Type::List(Box::new(t)));
    program.functions[0].params.push(("deep".into(), deep));
    assert!(CheckedModule::from_source(program)
        .err()
        .unwrap()
        .contains("nesting"));
}
