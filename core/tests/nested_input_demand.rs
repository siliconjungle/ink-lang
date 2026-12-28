use ink_core::{
    core::{CheckedModule, Expr},
    input_demand::{self, Demand},
    syntax,
};

fn record(fields: &[(&str, Demand)]) -> Demand {
    Demand::Record(
        fields
            .iter()
            .map(|(name, d)| ((*name).into(), d.clone()))
            .collect(),
    )
}
fn list(d: Demand) -> Demand {
    Demand::List(Box::new(d))
}
fn module(extra: &str) -> CheckedModule {
    let source = format!("module NestedDemand;record Detail{{key:u32,value:f32,}}record Row{{detail:Detail,items:List<Detail>,unused:f32,}}{extra}");
    CheckedModule::from_source(syntax::parse(&source).unwrap()).unwrap()
}
fn demand(m: &CheckedModule, name: &str) -> Vec<Demand> {
    input_demand::paths(
        m.program()
            .functions
            .iter()
            .find(|f| f.name == name)
            .unwrap(),
        m.program(),
    )
}

#[test]
fn nested_fields_follow_aliases_helpers_and_selected_list_elements() {
    let m = module(
        r#"
fn key(d:Detail)->u32{return d.key;}
fn row(r:Row)->u32{let d=r.detail;return key(d);}
fn rows(xs:List<Row>)->u32{return sum(xs.map(fn(r)=>row(r)));}
fn inner(r:Row)->u32{return sum(r.items.map(fn(d)=>d.key));}
fn nested(xs:List<List<Row>>)->u32{return sum(xs.map(fn(ys)=>sum(ys.map(fn(r)=>r.detail.key))));}
fn selected(xs:List<Row>)->u32{return sum(xs.map(fn(r)=>r.detail).filter(fn(d)=>d.key>0).map(fn(d)=>d.key));}
"#,
    );
    let key = record(&[("key", Demand::All)]);
    let row = record(&[("detail", key.clone())]);
    assert_eq!(demand(&m, "row"), vec![row.clone()]);
    assert_eq!(demand(&m, "rows"), vec![list(row.clone())]);
    assert_eq!(demand(&m, "inner"), vec![record(&[("items", list(key))])]);
    assert_eq!(demand(&m, "nested"), vec![list(list(row.clone()))]);
    assert_eq!(demand(&m, "selected"), vec![list(row)]);
}

#[test]
fn escapes_equality_unknown_consumers_and_accumulators_keep_complete_subtrees() {
    let m = module(
        r#"
fn escape(r:Row)->Detail{return r.detail;}
fn equal(r:Row,s:Row)->Bool{return r.detail==s.detail;}
fn whole(xs:List<Row>)->List<Row>{return xs;}
fn mapped(xs:List<Row>)->List<Detail>{return xs.map(fn(r)=>r.detail);}
fn nested_escape(r:Row)->List<Detail>{return r.items;}
fn folded(xs:List<Row>,r:Row)->Row{return foldr(xs,r,fn(x)=>fn(acc)=>choose(x.detail.key>0,x,acc));}
fn unconsumed(r:Row)->u32{let detail=r.detail;return 0;}
"#,
    );
    let detail = record(&[("detail", Demand::All)]);
    assert_eq!(demand(&m, "escape"), vec![detail.clone()]);
    assert_eq!(demand(&m, "equal"), vec![detail.clone(), detail.clone()]);
    assert_eq!(demand(&m, "whole"), vec![Demand::All]);
    assert_eq!(demand(&m, "mapped"), vec![list(detail)]);
    assert_eq!(
        demand(&m, "nested_escape"),
        vec![record(&[("items", Demand::All)])]
    );
    assert_eq!(demand(&m, "folded"), vec![list(Demand::All), Demand::All]);
    assert_eq!(
        demand(&m, "unconsumed"),
        vec![record(&[("detail", record(&[]))])]
    );
}

#[test]
fn lexical_shadowing_and_concatenated_sources_keep_separate_paths() {
    let m = module(
        r#"
fn shadow(r:Row,s:Row)->u32{let d=r.detail;let r=s;return d.key+r.detail.key;}
fn joined(xs:List<Row>,ys:List<Row>)->u32{return sum(xs.concat(ys).map(fn(r)=>r.detail.key));}
fn lazy(r:Row,s:Row,choose_first:Bool)->u32{return choose(choose_first,r.detail.key,s.detail.key);}
"#,
    );
    let row = record(&[("detail", record(&[("key", Demand::All)]))]);
    assert_eq!(demand(&m, "shadow"), vec![row.clone(), row.clone()]);
    assert_eq!(
        demand(&m, "joined"),
        vec![list(row.clone()), list(row.clone())]
    );
    assert_eq!(demand(&m, "lazy"), vec![row.clone(), row, Demand::All]);
}

#[test]
fn checked_helper_preconditions_retain_complete_arguments_and_cycles_fail_closed() {
    let m = module("fn run(r:Row)->u32{return r.detail.key;}");
    let mut p = m.program().clone();
    p.functions[0].body = Expr::Call("run".into(), vec![Expr::Var("r".into())]);
    assert_eq!(input_demand::paths(&p.functions[0], &p), vec![Demand::All]);
    // Unknown callees conservatively observe every argument.
    p.functions[0].body = Expr::Call("unknown".into(), vec![Expr::Var("r".into())]);
    assert_eq!(input_demand::paths(&p.functions[0], &p), vec![Demand::All]);
    assert!(matches!(demand(&m, "run")[0], Demand::Record(_)));
    let m = module(
        "fn helper(d:Detail)->u32{return d.key;}fn run(r:Row)->u32{return helper(r.detail);}",
    );
    let mut p = m.program().clone();
    p.contracts
        .precondition_checks
        .insert("helper".into(), "guard".into());
    let f = p.functions.iter().find(|f| f.name == "run").unwrap();
    assert_eq!(
        input_demand::paths(f, &p),
        vec![record(&[("detail", Demand::All)])]
    );
}

#[test]
fn indexed_helper_resolution_is_local_to_each_program_and_walk() {
    let helpers = (0..32)
        .map(|i| format!("fn ignore{i}()->u32{{return {i};}}"))
        .collect::<String>();
    let left = module(&format!(
        "{helpers}fn get(d:Detail)->u32{{return d.key;}}
         fn top(r:Row)->u32{{return get(r.detail);}}
         fn flat(d:Detail)->u32{{return get(d);}}"
    ));
    let right = module(&format!(
        "{helpers}fn get(d:Detail)->f32{{return d.value;}}
         fn top(r:Row)->f32{{return get(r.detail);}}
         fn flat(d:Detail)->f32{{return get(d);}}"
    ));
    let check = |m: &CheckedModule, field: &str| {
        let p = m.program();
        let flat = ink_core::declarations::function(p, "flat").unwrap();
        assert_eq!(
            input_demand::fields(flat, p),
            vec![Some([field.to_owned()].into_iter().collect())]
        );
        assert_eq!(
            demand(m, "top"),
            vec![record(&[("detail", record(&[(field, Demand::All)]))])]
        );
    };
    ink_core::declarations::indexed(left.program(), || {
        check(&left, "key");
        check(&right, "value");
        check(&left, "key");
    });
}
