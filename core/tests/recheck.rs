use ink_core::{
    core::{CheckedModule, Expr, Program, Type},
    syntax::parse,
};

fn original() -> CheckedModule {
    let p = parse(
        r#"module Edit;
    record Item { word:u32, }
    fn get(x:Item)->u32{return x.word;}
    fn norm(v:u32)->u32{return v+1;}
    fn top(x:Item)->u32{return norm(get(x));}
    state Values:Table<u32,u32> = Table.empty();
    change put(k:u32,v:u32)->Unit writes(Values){Values.put(k,norm(v));return ();}
    "#,
    )
    .unwrap();
    CheckedModule::from_source(p).unwrap()
}
fn compare(old: &CheckedModule, p: Program) -> Result<usize, String> {
    let full = CheckedModule::from_source(p.clone());
    let cached = old.recheck(p);
    match (full, cached) {
        (Ok(left), Ok((right, n))) => {
            assert_eq!(left.bytes().unwrap(), right.bytes().unwrap());
            assert_eq!(left.identity().unwrap(), right.identity().unwrap());
            Ok(n)
        }
        (Err(a), Err(b)) => {
            assert_eq!(a, b);
            Err(a)
        }
        _ => panic!("incremental and full admission disagree"),
    }
}
#[test]
fn pure_body_reuse_requires_an_identical_type_environment() {
    let old = original();
    let clean = old.program();
    assert_eq!(compare(&old, clean.clone()), Ok(3));
    let mut p = clean.clone();
    p.functions[1].body = Expr::Num(5);
    assert_eq!(compare(&old, p.clone()), Ok(2));
    p.functions[1].params[0].0 = "renamed".into();
    assert_eq!(compare(&old, p.clone()), Ok(0));
    p.functions.swap(0, 2);
    assert_eq!(compare(&old, p), Ok(0));
    let mut p = clean.clone();
    p.records.get_mut("Item").unwrap()[0].1 = Type::Bool;
    assert!(compare(&old, p).is_err());
    let mut p = clean.clone();
    p.functions[1].result = Type::Bool;
    p.functions[1].body = Expr::Bool(true);
    assert!(compare(&old, p).is_err());
    let mut p = clean.clone();
    p.functions[1].body = Expr::Bool(true);
    assert!(compare(&old, p).is_err());
}
#[test]
fn changes_still_recheck_state_recursion_and_ownership() {
    let old = original();
    let mut p = old.program().clone();
    p.actions[0].writes.clear();
    assert!(compare(&old, p).is_err());
    let mut p = old.program().clone();
    p.functions[0].body = Expr::Call("top".into(), vec![Expr::Var("x".into())]);
    assert!(compare(&old, p).is_err());
    let mut p = old.program().clone();
    p.functions[1].body = Expr::Call("undefined".into(), vec![]);
    assert!(compare(&old, p).is_err());
    let owned=parse("module O; fn b()->u32 {let t:Buffer<u32>=buffer_fill(3,5); return t.len();} fn unchanged()->Bool{return true;}").unwrap();
    let module = CheckedModule::from_source(owned).unwrap();
    let p=parse("module O; fn b()->u32 {let t:Buffer<u32>=buffer_fill(3,5);let a=t.freeze();return length(a)+t.len();} fn unchanged()->Bool{return true;}").unwrap();
    assert!(compare(&module, p).is_err());
}
#[test]
fn long_edit_sequence_mirrors_separate_admission() {
    let mut old = original();
    for i in 0..192u64 {
        let mut p = old.program().clone();
        p.functions[1].body = match i % 7 {
            0 => Expr::String("rejected".into()),
            1 => Expr::Call("norm".into(), vec![Expr::Num(i)]),
            2 => Expr::Var("missing".into()),
            _ => Expr::Num(i),
        };
        if let Ok(n) = compare(&old, p.clone()) {
            assert_eq!(n, 2);
            let (new, _) = old.recheck(p).unwrap();
            old = CheckedModule::from_bytes(&new.bytes().unwrap()).unwrap();
        }
    }
}

#[test]
fn isolated_record_edits_invalidate_constructors_and_annotations() {
    let old = CheckedModule::from_source(
        parse(
            r#"module RecordEdit;
    record Private { n:u32, }
    fn stable(x:u32)->u32 { return x+1; }
    fn make()->u32 { let p=Private{n:5}; return p.n; }
    fn local()->u32 { let values:List<Private>=[]; return length(values); }
    "#,
        )
        .unwrap(),
    )
    .unwrap();
    let mut p = old.program().clone();
    p.records.get_mut("Private").unwrap()[0].1 = Type::Bool;
    assert!(compare(&old, p).is_err());
    let mut p = old.program().clone();
    p.records
        .insert("Unrelated".into(), vec![("x".into(), Type::U32)]);
    assert_eq!(compare(&old, p), Ok(3));
    let mut p = old.program().clone();
    p.records.get_mut("Private").unwrap()[0].1 = Type::U64;
    p.functions[1].body = Expr::Num(2);
    // The unchanged empty list annotation mentions the changed record.
    assert_eq!(compare(&old, p), Ok(1));
}

#[test]
fn record_paths_through_containers_force_fresh_inference() {
    let old = CheckedModule::from_source(
        parse(
            r#"module RecordPath;
    record Child { n:u32, }
    record Parent { values: List<Child>, }
    fn count_items(parent:Parent)->u32 {return length(parent.values);}
    "#,
        )
        .unwrap(),
    )
    .unwrap();
    let mut p = old.program().clone();
    p.records.get_mut("Child").unwrap()[0].1 = Type::U64;
    assert_eq!(compare(&old, p), Ok(0));
}
