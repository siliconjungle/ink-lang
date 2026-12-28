use ink_core::{core::CheckedModule, input_demand, syntax};
use std::collections::BTreeSet;
#[test]
fn helper_binding_chains_use_bounded_stack_without_changing_the_call_cutoff() {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            for count in [60, 70] {
                let mut source = String::from("module Chain;record Row{key:u32,unused:f32,}");
                for i in 0..count {
                    source.push_str(&format!("fn hop{i}(r:Row)->u32{{"));
                    for j in 0..24 {
                        source.push_str(&format!("let p{j}:u32={j};"));
                    }
                    source.push_str(&if i == 0 {
                        "return r.key;}".to_owned()
                    } else {
                        format!("return hop{}(r);}}", i - 1)
                    });
                }
                source.push_str(&format!("fn main(r:Row)->u32{{return hop{}(r);}}", count - 1));
                let m = CheckedModule::from_source(syntax::parse(&source).unwrap()).unwrap();
                let f = m
                    .program()
                    .functions
                    .iter()
                    .find(|f| f.name == "main")
                    .unwrap();
                assert_eq!(
                    input_demand::fields(f, m.program()),
                    vec![if count == 60 { set(&["key"]) } else { None }]
                );
            }
        })
        .unwrap()
        .join()
        .unwrap();
}
fn demand(body: &str) -> Vec<Option<BTreeSet<String>>> {
    let source=format!("module Demand; record Row{{key:u32,value:f32,flag:Bool,}} pub fn helper(xs:List<Row>)->u32{{return length(xs);}} pub fn run(xs:List<Row>,r:Row,cut:u32)->u32{{return {body};}}");
    let m = CheckedModule::from_source(syntax::parse(&source).unwrap()).unwrap();
    let f = m
        .program()
        .functions
        .iter()
        .find(|f| f.name == "run")
        .unwrap();
    input_demand::fields(f, m.program())
}
fn set(xs: &[&str]) -> Option<BTreeSet<String>> {
    Some(xs.iter().map(|x| (*x).into()).collect())
}
#[test]
fn demanded_fields_follow_bindings_callbacks_and_whole_observations() {
    for body in [
        "foldr(xs.filter(fn(x)=>x.flag).map(fn(x)=>x.key),cut,fn(x)=>fn(acc)=>x+acc)",
        "foldl(xs,cut,fn(x)=>fn(acc)=>choose(x.flag,x.key+acc,acc))",
    ] {
        let d = demand(body);
        assert_eq!(d[0], set(&["flag", "key"]));
        assert_eq!(d[1], set(&[]));
    }
    assert_eq!(demand("length(xs.map(fn(x)=>x.value))")[0], set(&["value"]));
    assert_eq!(demand("length(xs)")[0], set(&[]));
    assert_eq!(demand("r.key")[1], set(&["key"]));
    assert_eq!(demand("choose(xs==xs,1,0)")[0], None);
    assert_eq!(demand("helper(xs)")[0], set(&[]));
    assert_eq!(demand("length(xs.filter(fn(r)=>r.key>cut))")[1], set(&[]));
}
#[test]
fn escaping_records_accumulators_nested_values_and_unknown_operations_stay_complete() {
    let source = r#"module Escapes;
record Row{key:u32,value:f32,flag:Bool,}
pub fn id(xs:List<Row>)->List<Row>{return xs.filter(fn(x)=>x.flag);}
pub fn map_id(xs:List<Row>)->List<Row>{return xs.map(fn(x)=>x);}
pub fn choose_row(xs:List<Row>,r:Row)->Row{return foldr(xs,r,fn(x)=>fn(acc)=>choose(x.flag,x,acc));}
pub fn nested(xs:List<Row>)->List<List<Row>>{return xs.map(fn(x)=>list(x));}
pub fn aliases(xs:List<Row>,ys:List<Row>)->u32{return length(xs.concat(ys).filter(fn(x)=>x.key>0));}
pub fn shadow(xs:List<Row>)->u32{let alias=xs;let xs=list(Row{key:0,value:0.0,flag:false});return length(alias.filter(fn(x)=>x.key>0))+length(xs);}
pub fn sliced(xs:List<Row>)->u32{return length(xs.take(3).drop(1).filter(fn(x)=>x.flag));}
pub fn zipped(xs:List<Row>,ys:List<Row>)->List<u32>{return xs.zip(ys,fn(x)=>fn(y)=>x.key+y.key);}
"#;
    let m = CheckedModule::from_source(syntax::parse(source).unwrap()).unwrap();
    for f in &m.program().functions {
        let d = input_demand::fields(f, m.program());
        match f.name.as_str() {
            "aliases" | "zipped" | "shadow" => assert!(d.iter().all(|x| *x == set(&["key"]))),
            "sliced" => assert_eq!(d[0], set(&["flag"])),
            _ => assert!(d.iter().all(Option::is_none)),
        }
    }
}

#[test]
fn helper_calls_track_provenance_with_separate_scopes_and_early_stop() {
    let source = r#"module Helpers;
record Row{key:u32,value:f32,flag:Bool,}
fn key(r:Row)->u32{return r.key;}
fn selected(xs:List<Row>)->List<Row>{return xs.filter(fn(x)=>x.flag);}
fn result(xs:List<Row>)->u32{return fold_until(selected(xs),0,fn(x)=>fn(acc)=>x.key>7,fn(x)=>fn(acc)=>key(x)+acc);}
pub fn run(xs:List<Row>)->u32{return result(xs);}
pub fn escape(xs:List<Row>)->List<Row>{return selected(xs);}
pub fn equal(xs:List<Row>)->Bool{return selected(xs)==xs;}
"#;
    let m = CheckedModule::from_source(syntax::parse(source).unwrap()).unwrap();
    for f in &m.program().functions {
        let d = input_demand::fields(f, m.program());
        match f.name.as_str() {
            "key" => assert_eq!(d[0], set(&["key"])),
            "run" | "result" => assert_eq!(d[0], set(&["flag", "key"])),
            _ => assert_eq!(d[0], None),
        }
    }
}
#[test]
fn cycles_and_expansion_budget_fail_closed() {
    let source="module Recursion; record Row{key:u32,value:f32,flag:Bool,} pub fn run(xs:List<Row>)->u32{return length(xs);}";
    let m = CheckedModule::from_source(syntax::parse(source).unwrap()).unwrap();
    let mut p = m.program().clone();
    p.functions[0].body =
        ink_core::core::Expr::Call("run".into(), vec![ink_core::core::Expr::Var("xs".into())]);
    assert_eq!(input_demand::fields(&p.functions[0], &p)[0], None);
    let mut p = m.program().clone();
    p.functions[0].name = "h0".into();
    for i in 1..19 {
        let mut f = p.functions[0].clone();
        f.name = format!("h{i}");
        let call = ink_core::core::Expr::Call(
            format!("h{}", i - 1),
            vec![ink_core::core::Expr::Var("xs".into())],
        );
        f.body = ink_core::core::Expr::Binary("+".into(), Box::new(call.clone()), Box::new(call));
        p.functions.push(f);
    }
    assert_eq!(
        input_demand::fields(p.functions.last().unwrap(), &p)[0],
        None
    );
}

#[test]
fn binary32_vector_roots_are_component_demands_and_whole_uses_stay_complete() {
    let source = r#"module Vectors;
record Row{at:Vec3<f32>,key:u32,}
fn first(v:Vec3<f32>)->f32{return v.x;}
pub fn kick(vs:List<Vec3<f32>>,dt:f32,g:Vec3<f32>)->List<Vec3<f32>>{return vs.map(fn(v)=>vec3(v.x+g.x*dt,v.y+g.y*dt,v.z+g.z*dt));}
pub fn drift(ps:List<Vec3<f32>>,vs:List<Vec3<f32>>)->List<f32>{return ps.zip(vs,fn(p)=>fn(v)=>p.x+v.y);}
pub fn alias(v:Vec3<f32>)->f32{let w=v;return w.z+first(w);}
pub fn kept(vs:List<Vec3<f32>>)->u32{return length(vs.filter(fn(v)=>v.x>0.0));}
pub fn folded(vs:List<Vec3<f32>>)->f32{return foldl(vs,0.0,fn(v)=>fn(acc)=>acc+v.y);}
pub fn unread(vs:List<Vec3<f32>>,v:Vec3<f32>)->u32{return length(vs);}
pub fn identity(v:Vec3<f32>)->Vec3<f32>{return v;}
pub fn equal(a:Vec3<f32>,b:Vec3<f32>)->Bool{return a==b;}
pub fn selected(vs:List<Vec3<f32>>)->List<Vec3<f32>>{return vs.filter(fn(v)=>v.x>0.0);}
pub fn mapped(vs:List<Vec3<f32>>)->List<Vec3<f32>>{return vs.map(fn(v)=>v);}
pub fn stored(v:Vec3<f32>)->Row{return Row{at:v,key:1};}
pub fn carried(vs:List<Vec3<f32>>,v:Vec3<f32>)->Vec3<f32>{return foldl(vs,v,fn(x)=>fn(acc)=>choose(x.x>acc.x,x,acc));}
pub fn indexed(vs:List<Vec3<f32>>,i:u32,v:Vec3<f32>)->f32{return vs.at_or(i,v).x;}
pub fn words(v:Vec3<u32>)->u32{return v.x;}
pub fn scalars(xs:List<f32>)->f32{return sum(xs);}
"#;
    let m = CheckedModule::from_source(syntax::parse(source).unwrap()).unwrap();
    for f in &m.program().functions {
        let d = input_demand::fields(f, m.program());
        match f.name.as_str() {
            "first" => assert_eq!(d, vec![set(&["x"])]),
            "kick" => assert_eq!(d, vec![set(&["x", "y", "z"]), None, set(&["x", "y", "z"])]),
            "drift" => assert_eq!(d, vec![set(&["x"]), set(&["y"])]),
            "alias" => assert_eq!(d, vec![set(&["x", "z"])]),
            "kept" => assert_eq!(d, vec![set(&["x"])]),
            "folded" => assert_eq!(d, vec![set(&["y"])]),
            "unread" => assert_eq!(d, vec![set(&[]), set(&[])]),
            // A vector observed as a whole keeps its complete conversion, and
            // so does every root that is not a binary32 vector.
            "identity" | "equal" | "selected" | "mapped" | "stored" | "carried" | "indexed"
            | "words" | "scalars" => {
                assert!(d.iter().all(Option::is_none), "{}", f.name)
            }
            other => panic!("unexpected function {other}"),
        }
    }
}

#[test]
fn empty_helper_calls_do_not_hide_later_observations_or_shadowed_names() {
    let source = r#"
module Scope;
record Row{key:u32,value:u32,}
fn read(r:Row)->u32{return r.key;}
fn shadow(r:Row)->u32{
    let a=read(Row{key:2,value:3});
    let b=read(r);
    let r=Row{key:4,value:5};
    return a+b+r.value;
}
fn nested(r:Row)->u32 {
    let xs=list(Row{key:6,value:7});
    return sum(xs.map(fn(r)=>r.value))+read(r);
}
fn mixed(r:Row,s:Row)->u32{
    let a=read(r);
    let b=read(Row{key:2,value:3});
    return a+b+read(s);
}"#;
    let m = CheckedModule::from_source(syntax::parse(source).unwrap()).unwrap();
    for f in &m.program().functions {
        assert_eq!(
            input_demand::fields(f, m.program()),
            vec![set(&["key"]); f.params.len()],
            "{}",
            f.name,
        );
    }
}

#[test]
fn repeated_empty_helpers_charge_the_full_walk_at_the_exact_limit() {
    // h0 visits one node. hn visits 2 * cost(n-1) + 3 nodes, counting
    // the two call sites and the addition. Counting the caller's plus
    // and call contributes (4 << n) - 1 nodes for each term.
    let mut source =
        String::from("module Budget;record Row{key:u32,value:u32,} fn h0()->u32{return 0;}");
    for n in 1..=13 {
        let prev = n - 1;
        source.push_str(&format!("fn h{n}()->u32{{return h{prev}()+h{prev}();}}"));
    }
    let mut body = String::from("r.key");
    let mut nodes = 2;
    for n in [13, 13, 13, 8, 7, 5, 3, 0] {
        body.push_str(&format!("+h{n}()"));
        nodes += (4 << n) - 1;
    }
    assert_eq!(nodes, 99_998);
    source.push_str(&format!(
        "fn exact(r:Row)->u32{{return {body}+0;}}
         fn over(r:Row)->u32{{return {body}+h0();}}"
    ));
    let m = CheckedModule::from_source(syntax::parse(&source).unwrap()).unwrap();
    for (name, expected) in [("exact", set(&["key"])), ("over", None)] {
        let f = m
            .program()
            .functions
            .iter()
            .find(|f| f.name == name)
            .unwrap();
        assert_eq!(
            input_demand::fields(f, m.program()),
            vec![expected],
            "{name}"
        );
    }
}
