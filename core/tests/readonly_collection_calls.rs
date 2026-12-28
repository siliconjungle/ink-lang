use ink_core::{
    core::{CheckedModule, Program},
    eval,
    local_collections::readonly_map_parameter,
    syntax::parse,
};
use serde_json::json;

fn observes(module: &Program, name: &str, slot: usize) -> bool {
    let f = module.functions.iter().find(|f| f.name == name).unwrap();
    readonly_map_parameter(module, f, slot)
}

#[test]
fn observations_are_per_formal_and_follow_ordinary_calls() {
    let p = CheckedModule::from_source(
        parse(
            r#"module observations;
        fn known(k:u32, seen:Map<u32,Bool>)->Bool {return seen.contains(k);}
        fn lookup(ids:List<u32>, index:Map<u32,u32>)->List<u32> {
            return ids.map(fn(id)=>index.get_or(id,99));
        }
        fn forward(m:Map<u32,u32>, xs:List<u32>)->List<u32> {return lookup(xs,m);}
        fn mixed(x:Map<u32,u32>, y:Map<u32,u32>)->u32 {
            return y.set(1,x.get_or(1,0)).len();
        }
        fn run()->List<u32> {
            let m:Map<u32,u32> =Map.empty();
            return forward(m.set(3,14),[3,7,3]);
        }
    "#,
        )
        .unwrap(),
    )
    .unwrap()
    .into_program();
    assert!(observes(&p, "known", 1));
    assert!(!observes(&p, "known", 0));
    assert!(observes(&p, "lookup", 1));
    assert!(observes(&p, "forward", 0));
    assert!(observes(&p, "mixed", 0));
    assert!(!observes(&p, "mixed", 1));
    assert_eq!(
        eval::call(&p, "run", vec![], &mut 100_000).unwrap().json(),
        json!([14, 99, 14])
    );
}

#[test]
fn lexical_shadowing_does_not_hide_initializers_or_sibling_uses() {
    let p = parse(
        r#"module scopes;
        fn shadow(m:Map<u32,u32>, xs:List<u32>)->List<u32> {
            let hit=m.contains(0);
            return xs.map(fn(m)=>m+1);
        }
        fn rebound(m:Map<u32,u32>)->u32 {
            let m=m.remove(0);
            return m.len();
        }
        fn aliased(m:Map<u32,u32>)->u32 {let copy=m;return copy.len();}
        fn both(m:Map<u32,u32>, k:u32)->u32 {
            return choose(k==0,m.len(),m.set(k,7).len());
        }
        fn badDefault(m:Map<u32,u32>)->u32 {return m.get_or(0,m.remove(1).len());}
    "#,
    )
    .unwrap();
    assert!(observes(&p, "shadow", 0));
    for name in ["rebound", "aliased", "both", "badDefault"] {
        assert!(!observes(&p, name, 0), "{name}");
    }
}

#[test]
fn captured_transfers_are_rejected_even_through_helpers() {
    for body in [
        "m.set(k,1).len()",
        "drain(m,k)",
        "alias(m)",
        "escape(m).len()",
        "wrap(m).table.len()",
    ] {
        let source = format!(
            r#"module transfers;
            record Store {{table:Map<u32,u32>,}}
            fn mutate(k:u32,m:Map<u32,u32>)->u32 {{return m.remove(k).len();}}
            fn drain(m:Map<u32,u32>,k:u32)->u32 {{return mutate(k,m);}}
            fn alias(m:Map<u32,u32>)->u32 {{let copy=m;return copy.len();}}
            fn escape(m:Map<u32,u32>)->Map<u32,u32> {{return m;}}
            fn wrap(m:Map<u32,u32>)->Store {{return Store{{table:m}};}}
            fn indirect(m:Map<u32,u32>,k:u32)->u32 {{return {body};}}
            fn run(xs:List<u32>, s:Store)->List<u32> {{
                return xs.map(fn(k)=>indirect(s.table,k));
            }}
        "#
        );
        let p = parse(&source).unwrap();
        assert!(!observes(&p, "indirect", 0), "{body}");
        let error = CheckedModule::from_source(p)
            .err()
            .expect("accepted captured transfer");
        assert!(error.contains("callback cannot consume"), "{body}: {error}");
    }
}

#[test]
fn forwarding_cycles_and_unknown_targets_cannot_prove_a_loan() {
    let p = parse(
        r#"module edges;
        fn left(m:Map<u32,u32>)->u32 {return right(m);}
        fn right(m:Map<u32,u32>)->u32 {return left(m);}
        fn unknown(m:Map<u32,u32>)->u32 {return missing(m);}
    "#,
    )
    .unwrap();
    for name in ["left", "right", "unknown"] {
        assert!(!observes(&p, name, 0));
    }
}

#[test]
fn repeated_observers_retain_the_owner_across_nested_maps_and_decode() {
    let module = CheckedModule::from_source(
        parse(
            r#"module Layouts;
        record Used {assigned:Map<u32,Bool>,}
        fn known(k:u32, seen:Map<u32,Bool>)->Bool {return seen.contains(k);}
        record Edit {hit:Bool,}
        fn edit(k:u32, seen:Map<u32,Bool>)->Edit {return Edit{hit:known(k,seen)};}
        fn order(ids:List<u32>, lookup:Map<u32,u32>)->List<u32> {
            return ids.map(fn(id)=>lookup.get_or(id,99));
        }
        fn keep()->List<Bool> {
            let seen:Map<u32,Bool> =Map.empty();
            let used=Used{assigned:seen.set(3,false)};
            let ids:List<u32> =[3,5,3];
            let edits=ids.map(fn(k)=>edit(k,used.assigned).hit);
            let next=used.assigned.set(5,true);
            return edits.concat([next.contains(5)]);
        }
        fn selected()->List<List<u32>> {
            let empty:Map<u32,u32> =Map.empty();
            let lookup=empty.set(3,14).set(5,25);
            let groups:List<List<u32>> =[[3,7,3],[5,3]];
            let rows=groups.map(fn(ids)=>order(ids,lookup));
            return rows.concat([order([3,5],lookup.remove(3))]);
        }
        fn stopped()->u32 {
            let empty:Map<u32,Bool> =Map.empty();
            let ids:List<u32> =[1];
            let result=repeat_until(5,empty,
                fn(acc)=>ids.map(fn(k)=>known(k,acc)).at_or(0,false),
                fn(i)=>fn(acc)=>acc.set(i,true));
            return result.len();
        }
        fn indexed()->List<Bool> {
            let seen:Map<u32,Bool> =Map.empty();
            let table=seen.set(2,true);
            let ids:List<u32> =[2,1,2];
            return ids.map_indexed(fn(i)=>fn(seen)=>known(i+seen,table));
        }
    "#,
        )
        .unwrap(),
    )
    .unwrap();
    let p = CheckedModule::from_bytes(&module.bytes().unwrap())
        .unwrap()
        .into_program();
    for (name, expected) in [
        ("keep", json!([true, false, true, true])),
        ("selected", json!([[14, 99, 14], [25, 14], [99, 25]])),
        ("stopped", json!(2)),
        ("indexed", json!([true, true, false])),
    ] {
        assert_eq!(
            eval::call(&p, name, vec![], &mut 100_000).unwrap().json(),
            expected,
            "{name}"
        );
    }
}

#[test]
fn loans_exclude_competing_moves_and_computed_places() {
    for expr in [
        "read(s.table,s.table.remove(k).len())",
        "read(s.table,consume(s))",
        "reverse(consume(s),s.table)",
        "read(choose(k==0,s.table,s.table),k)",
        "mixed(s.table,s.table)",
        "read(s.table,length(xs.take(consume(s))))",
        "read(s.table,length(xs.drop(consume(s))))",
        "read(s.table,length(xs.concat([consume(s)])))",
    ] {
        let source = format!(
            r#"module Conflicts;
            record Store {{table:Map<u32,u32>,}}
            fn read(m:Map<u32,u32>,k:u32)->u32 {{return m.get_or(k,0);}}
            fn reverse(k:u32,m:Map<u32,u32>)->u32 {{return m.get_or(k,0);}}
            fn consume(s:Store)->u32 {{return s.table.len();}}
            fn mixed(m:Map<u32,u32>,n:Map<u32,u32>)->u32 {{return n.remove(m.len()).len();}}
            fn run(xs:List<u32>,s:Store)->List<u32> {{return xs.map(fn(k)=>{expr});}}
        "#
        );
        let error = CheckedModule::from_source(parse(&source).unwrap())
            .err()
            .expect("accepted conflicting access");
        assert!(
            error.contains("callback cannot consume") || error.contains("used after move"),
            "{expr}: {error}"
        );
    }
}

#[test]
fn an_ordinary_read_call_still_transfers_ownership() {
    let p = parse(
        r#"module Moves;
        fn observe(m:Map<u32,u32>)->u32 {return m.len();}
        fn run(m:Map<u32,u32>)->u32 {let n=observe(m);return n+m.len();}
    "#,
    )
    .unwrap();
    let error = CheckedModule::from_source(p)
        .err()
        .expect("ordinary move was lost");
    assert!(error.contains("used after move"), "{error}");
}
