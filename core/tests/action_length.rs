use ink_core::{action_ir::CheckedActions, core::CheckedModule, stateful::Runtime, syntax::parse};
use serde_json::json;

fn checked(source: &str) -> CheckedModule {
    let module = CheckedModule::from_source(parse(source).unwrap()).unwrap();
    CheckedActions::elaborate(&module).unwrap();
    CheckedModule::from_bytes(&module.bytes().unwrap()).unwrap()
}

#[test]
fn list_length_in_queries_and_changes_uses_the_same_checked_pure_operation() {
    let source = r#"module Length;
        record Move { steps:List<String>, }
        state Sizes:Table<u32,u32>=Table.empty();
        query size(move:Move)->u32 {return length(move.steps);}
        query lengths(moves:List<Move>)->List<u32>{
            return moves.map(fn(m)=>length(m.steps));
        }
        change store(id:u32,items:List<String>)->u32 writes(Sizes) {
            let n=length(items);
            Sizes.put(id,n);
            return n;
        }
        query saved()->u32 reads(Sizes) {return length(Sizes.keys());}
    "#;
    let module = checked(source);
    // Three string-list calls and one key-list call need just two pure bodies.
    assert_eq!(module.program().functions.len(), 2);
    let mut runtime = Runtime::new(module.into_program()).unwrap();
    for (name, args, expected) in [
        ("size", json!([{"steps":[]}]), json!(0)),
        (
            "lengths",
            json!([[{"steps":["jump","fly"]},{"steps":[]}]]),
            json!([2, 0]),
        ),
        ("saved", json!([]), json!(0)),
        ("store", json!([7, ["hit", "recover"]]), json!(2)),
        ("store", json!([7, []]), json!(0)),
        ("saved", json!([]), json!(1)),
    ] {
        assert_eq!(
            runtime.invoke_json(name, &args).unwrap().result.json(),
            expected
        );
    }
}

#[test]
fn keep_argument_effects_once_in_the_caller_and_preserve_lazy_branches() {
    let module = checked(
        r#"module Ordering;
        state Rows:Table<u32,u32>=Table.empty();
        change append()->List<u32> reads(Rows) writes(Rows) {
            let id=length(Rows.keys());
            Rows.put(id,id);
            return Rows.keys();
        }
        change run(yes:Bool)->u32 reads(Rows) writes(Rows) {
            return if yes {length(append())} else {length(Rows.values())};
        }
    "#,
    );
    let mut runtime = Runtime::new(module.into_program()).unwrap();
    for (arg, expected) in [(false, 0), (true, 1), (false, 1), (true, 2)] {
        assert_eq!(
            runtime
                .invoke_json("run", &json!([arg]))
                .unwrap()
                .result
                .json(),
            json!(expected)
        );
    }
}

#[test]
fn the_helper_is_hygienic_and_preserves_type_and_capability_checks() {
    let source = r#"module Hygiene;
        fn __ink_surface_0(x:u32)->u32 {return x;}
        query test(__ink_surface_1_items:List<u32>)->u32 {
            return __ink_surface_0(length(__ink_surface_1_items));
        }
    "#;
    let mut runtime = Runtime::new(checked(source).into_program()).unwrap();
    assert_eq!(
        runtime
            .invoke_json("test", &json!([[8, 7]]))
            .unwrap()
            .result
            .json(),
        json!(2)
    );

    for bad in [
        "query q(x:u32)->u32{return length(x);}",
        "query q()->u32{return length();}",
        "query q(xs:List<u32>)->u32{return length(xs,xs);}",
        "query q(xs:List<u32>)->Bool{return length(xs);}",
        "query q()->u32{return length(Rows.keys());}",
        "query q()->u32 reads(Rows){return length(write());}",
        "change bad()->u32 reads(Rows){return length(write());}",
    ] {
        let source = format!(
            r#"module Bad; state Rows:Table<u32,u32>=Table.empty();
            change write()->List<u32> writes(Rows){{Rows.put(1,2);return [1];}} {bad}"#
        );
        assert!(
            parse(&source).and_then(CheckedModule::from_source).is_err(),
            "{bad}"
        );
    }
}
