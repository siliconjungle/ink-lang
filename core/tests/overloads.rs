use ink_core::{
    check,
    core::{CheckedModule, Expr, Function, Program, Type},
    diagnostics, nesting, statecheck,
    syntax::parse,
};

fn unary(name: &str, arg: Expr) -> Expr {
    Expr::Call(name.into(), vec![arg])
}

fn both(expr: &Expr, ty: Type) {
    let program = Program::default();
    let env = check::Env::new();
    assert_eq!(check::infer(expr, &env, &program), Ok(ty.clone()));
    assert_eq!(statecheck::expression_type(&program, expr, &env), Ok(ty));
}

#[test]
fn nested_primitive_arguments_are_checked_once_even_under_float_hints() {
    nesting::with_compiler_stack(|| {
        let mut float = Expr::Double(4.0f64.to_bits());
        let mut word = Expr::Num(u64::MAX);
        for index in 0..40 {
            float = match index % 3 {
                0 => unary("sqrt", float),
                1 => unary("ceil", Expr::Neg(Box::new(float))),
                _ => unary(
                    "floor",
                    Expr::Binary("+".into(), Box::new(Expr::Num(1)), Box::new(float)),
                ),
            };
            word = unary("popcount", word);
        }
        both(&float, Type::F64);
        both(&word, Type::U32);
        both(&unary("sqrt", Expr::Num(1)), Type::F32);
    })
    .unwrap();
}

#[test]
fn rechecking_an_invalid_overload_still_points_at_the_bad_argument() {
    let mut body = Expr::Num(16_777_217);
    for _ in 0..10 {
        body = unary("sqrt", body);
    }
    let mut p = Program::default();
    p.functions.push(Function {
        name: "bad".into(),
        params: vec![],
        result: Type::F32,
        body,
    });
    let message = check::check(&p).unwrap_err();
    assert_eq!(
        message,
        "integer literal is not exact in f32; use a decimal literal"
    );
    let site = diagnostics::locate(&p, &message).unwrap();
    assert_eq!(site.term, &Expr::Num(16_777_217));
    assert_eq!(
        (site.declaration, site.occurrence, site.count),
        ("bad", 0, 1)
    );
    let invalid = Expr::Call(
        "sqrt".into(),
        vec![p.functions[0].body.clone(), Expr::Num(0)],
    );
    let env = check::Env::new();
    let expected = Err("sqrt: argument count mismatch".to_owned());
    assert_eq!(check::infer(&invalid, &env, &p), expected);
    assert_eq!(statecheck::expression_type(&p, &invalid, &env), expected);
}

#[test]
fn contextual_literals_and_other_arguments_still_check_in_their_own_scope() {
    let source = r#"module overloads;
        fn typed(x:f64)->f64{return sqrt(1 + floor(x));}
        fn narrow(x:u32)->u32{return popcount(word_not(x));}
        fn compare(x:u32)->Bool{return 1 + x < popcount(x);}
        state Value:f64=1.0f64;
        query rounded()->f64 reads(Value){return ceil(-sqrt(Value));}
    "#;
    let checked = CheckedModule::from_source(parse(source).unwrap()).unwrap();
    let bytes = checked.bytes().unwrap();
    assert_eq!(
        CheckedModule::from_bytes(&bytes).unwrap().bytes().unwrap(),
        bytes
    );
    for arg in [
        Expr::Bool(true),
        unary("is_finite", Expr::Float(0)),
        unary("sqrt", Expr::Var("missing".into())),
    ] {
        let expr = unary(
            "floor",
            Expr::Binary("+".into(), Box::new(Expr::Double(0)), Box::new(arg)),
        );
        let p = Program::default();
        let env = check::Env::new();
        assert!(check::infer(&expr, &env, &p).is_err());
        assert!(statecheck::expression_type(&p, &expr, &env).is_err());
    }
}

#[test]
fn overload_resolution_does_not_supply_a_table_presence_proof() {
    let source = r#"module counts;
        enum Error { Failed, }
        state Rows:Table<u32,u32> = Table.empty();
        change update(key:u32,other:u32,x:f64)->Result<Unit,Error> writes(Rows) {
            if Rows.contains(key) {
                Rows.replace(key,popcount(f64_bits(floor(sqrt(x)))));
            } else {
                Rows.insert(key,popcount(f64_bits(floor(sqrt(x)))));
            }
            return Ok(());
        }
    "#;
    CheckedModule::from_source(parse(source).unwrap()).unwrap();
    let wrong = source.replace("replace(key,", "replace(other,");
    let error = CheckedModule::from_source(parse(&wrong).unwrap()).unwrap_err();
    assert!(
        error.contains("needs proof that the key is present"),
        "{error}"
    );
}
