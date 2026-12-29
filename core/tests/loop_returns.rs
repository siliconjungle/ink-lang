use ink_core::{core::CheckedModule, eval, syntax};
use serde_json::{json, Value};

fn checked(body: &str) -> Result<CheckedModule, String> {
    syntax::parse(&format!("module exits;{body}")).and_then(CheckedModule::from_source)
}

fn run(body: &str, args: Value) -> Value {
    let p = checked(body).unwrap().into_program();
    let f = p.functions.iter().find(|f| f.name == "run").unwrap();
    let args = args.as_array().unwrap();
    assert_eq!(args.len(), f.params.len());
    let values = args
        .iter()
        .zip(&f.params)
        .map(|(v, (_, t))| eval::Value::from_program_json(v, t, &p).unwrap())
        .collect();
    // Less fuel than even a single complete 65536-step scan needs.
    eval::call(&p, "run", values, &mut 20_000).unwrap().json()
}

#[test]
fn mutable_initializers_can_use_result_signatures_before_argument_checking() {
    let source = r#"
        module entry;
        fn wrap(x:u32)->List<u32> {return [x];}
        fn run()->u32 {
            var rows=wrap(outer());
            if length(rows)>0 {rows=[rows.at_or(0,0)+1];}
            return rows.at_or(0,0);
        }
        fn outer()->u32 {return 5;}
    "#;
    let parsed = syntax::parse(source).unwrap();
    let program = CheckedModule::from_source(parsed).unwrap().into_program();
    assert_eq!(eval::call(&program, "run", vec![], &mut 1000).unwrap().json(), json!(6));
    let wrong = source.replace("outer()->u32 {return 5;", "outer()->Bool {return true;");
    assert!(CheckedModule::from_source(syntax::parse(&wrong).unwrap()).is_err());
}

#[test]
fn conditional_chains_share_scope_and_precedence_with_nested_blocks() {
    let source = r#"
        fn run(x:u32)->u32 {
            let price:u32=if x==0 {let x=x+10; x} else if x==1 {let x=x+19; x}
                else if x==2 {30} else {40} + 1;
            if x==0 {return price;}
            else if x==1 {let y=price+1; return y;}
            else if x==2 {return price+2;}
            return price+3;
        }"#;
    for (x, expected) in [11,22,33,44].into_iter().enumerate() {
        assert_eq!(run(source, json!([x])), json!(expected));
    }
    assert!(checked("fn run(b:Bool)->u32{return if b {1} else if !b {2};}").is_err());
    let leak=checked("fn run(b:Bool)->u32{if b {let q:u32=1;return q;} else if !b {return q;} return 0;}");
    assert!(leak.unwrap_err().contains("unbound name q"));
    let chain = "if false {1} else ".repeat(150);
    assert!(checked(&format!("fn run()->u32{{return {chain}{{2}};}}")).unwrap_err().contains("nesting"));
}

#[test]
fn value_blocks_keep_branch_and_callback_locals_in_scope() {
    let source = r#"
        record Build { drives:List<u32>, }
        fn make(x:u32)->List<u32> {return [x+1];}
        fn run(flag:Bool, x:u32)->List<u32> {
            let part=if flag {
                let x=x+2;
                let drives:List<u32>=make(x);
                Build{drives:drives}
            } else {Build{drives:[x]}};
            return part.drives.map(fn(n)=>{let x=n+x; let twice=x*2; twice});
        }"#;
    assert_eq!(run(source, json!([true, 3])), json!([18]));
    assert_eq!(run(source, json!([false, 3])), json!([12]));
    assert!(checked("fn run(f:Bool)->u32 {let a=if f {let b=2; b} else {3};return a+b;}").is_err());
    assert!(checked("fn run()->u32 {return {let v:Bool=2; 0};}").is_err());
    assert!(checked("fn run()->u32 {return {let v=1;};}").is_err());
}

#[test]
fn mutable_locals_keep_initializer_types_through_loop_and_branch_scopes() {
    let source = r#"
        fn run(seats:List<u32>, chosen:u32)->u32 {
            var last=chosen;
            for seat in seats {
                var local=seat==chosen;
                for neighbour in seats {
                    if neighbour==seat && neighbour==2 {local=true;}
                }
                if local {
                    var copied=seat;
                    copied=copied+1;
                    last=copied;
                }
            }
            return last;
        }"#;
    assert_eq!(run(source,json!([[9,2,5],5])),json!(6));
    assert_eq!(run(source,json!([[9,2,5],4])),json!(3));
    assert_eq!(run(source,json!([[],7])),json!(7));
    assert_eq!(run("fn run()->u64{var n=0;while n<5 limit 5{n=n+1;}return n;}",json!([])),json!(5));
    assert_eq!(run("fn run()->String{var s=\"a\";s=\"b\";return s;}",json!([])),json!("b"));
    assert!(checked("fn run()->Bool{var flag=true;flag=4;return flag;}").is_err());
    assert!(checked("fn run()->Bool{var flag=1==false;return flag;}").is_err());
    assert!(checked("fn run()->u32{var empty=Buffer.empty();return 0;}")
        .err().unwrap().contains("cannot infer type"));
}

#[test]
fn loop_return_spreads_a_local_after_a_conditional_empty_list() {
    let source = r#"
        record Turn { body:u32, events:List<u32>, }
        fn members()->List<u32> {return [7];}
        fn turn(xs:List<u32>)->Turn {return Turn{body:xs.at_or(0,1),events:[]};}
        fn run(skips:List<Bool>)->Turn {
            for skip in skips {
                let sites=if skip {[]} else {members()};
                let row=turn(sites);
                if skip {return row;}
                return Turn{..row,events:[row.body]};
            }
            return turn([9]);
        }"#;
    checked(&source.replace("let sites=", "let sites:List<u32>=")).unwrap();
    assert_eq!(
        run(source, json!([[false, true]])),
        json!({"body":7,"events":[7]})
    );
    assert_eq!(
        run(source, json!([[true, false]])),
        json!({"body":1,"events":[]})
    );
    assert_eq!(run(source, json!([[]])), json!({"body":9,"events":[]}));
}

#[test]
fn empty_list_conditionals_still_require_a_consistent_element_type() {
    let source = r#"
        fn run(skip:Bool, xs:List<u32>)->List<u32> {
            let first=choose(skip,[],xs);
            let second=choose(skip,xs,[]);
            return first.concat(second);
        }"#;
    for skip in [true, false] {
        assert_eq!(run(source, json!([skip, [4, 8]])), json!([4, 8]));
    }
    checked("fn run()->List<u32>{let xs:List<u32>=choose(true,[],[]);return xs;}").unwrap();
    for arms in ["[],[]", "[],1", "[],[false]", "[false],[]"] {
        let invalid = format!("fn run()->List<u32>{{let xs=choose(true,{arms});return xs;}}");
        assert!(checked(&invalid).is_err(), "{arms}");
    }
}

#[test]
fn list_returns_first_match_or_resumes_with_updated_locals() {
    let source = r#"
        record Hit { found:Bool, total:u32, }
        fn run(xs:List<u32>)->Hit {
            var total:u32=0;
            for x in xs {
                total=total+x;
                if x==4 { return Hit{found:true,total:total}; }
                total=total+1;
            }
            return Hit{found:false,total:total};
        }"#;
    assert_eq!(run(source, json!([[]])), json!({"found":false,"total":0}));
    assert_eq!(run(source, json!([[2,3]])), json!({"found":false,"total":7}));
    assert_eq!(run(source, json!([[2,4,4]])), json!({"found":true,"total":7}));
}

#[test]
fn ranges_stop_and_empty_ranges_fall_through() {
    assert_eq!(
        run("fn run()->u32{var x:u32=0;for i in 0..3{return i;}return x;}", json!([])),
        json!(0)
    );
    let source = r#"
        fn run()->u32 {
            for i in 3..3 { return i; }
            for i in 5..65541 {
                if i>6 { return i; }
            }
            return 99;
        }"#;
    assert_eq!(run(source, json!([])), json!(7));
}

#[test]
fn nested_returns_cross_scopes_without_rebinding_outer_names() {
    let source = r#"
        fn run(rows:List<List<u32>>)->u32 {
            var x:u32=30;
            var total:u32=0;
            for row in rows {
                if length(row)>0 {
                    for x in row {
                        total=total+x;
                        if x==4 {
                            let x=total+1;
                            for j in 2..4 {
                                if j==3 { return x+j; }
                            }
                        }
                    }
                }
                total=total+10;
            }
            return total+x;
        }"#;
    assert_eq!(run(source, json!([[[],[1],[2,4],[9]]])), json!(31));
    assert_eq!(run(source, json!([[[2,3],[]]])), json!(55));
}

#[test]
fn inclusive_list_and_exclusive_range_stops_both_preserve_the_first_answer() {
    let source = r#"
        fn run(xs:List<u32>)->u32 {
            var total:u32=0;
            for x in xs {
                total=total+x;
                for j in 1..4 {
                    if x>1 {return total*10+j;}
                }
            }
            return total;
        }"#;
    assert_eq!(run(source, json!([[1,2,3]])), json!(31));
    assert_eq!(run(source, json!([[1,2,0]])), json!(31));
    assert_eq!(run(source, json!([[1,2]])), json!(31));
    assert_eq!(run(source, json!([[1,0]])), json!(1));
}

#[test]
fn a_hit_skips_expensive_list_tail_and_function_continuation() {
    let source = r#"
        fn costly()->u32 {return repeat(65536,0,fn(i)=>fn(n)=>n+1);}
        fn run(xs:List<u32>)->u32 {
            for x in xs {
                if x==1 {return x;} else {return costly();}
            }
            return costly();
        }"#;
    assert_eq!(run(source, json!([[1,0]])), json!(1));
}

#[test]
fn while_tests_before_each_step_and_never_after_return() {
    let source = r#"
        fn running(i:u32)->Bool {
            if i==1 { return repeat(65536,0,fn(j)=>fn(n)=>n+1)==0; }
            return i<5;
        }
        fn run(start:u32)->u32 {
            var i:u32=start;
            while running(i) limit 4 {
                i=i+1;
                if i==1 { return 42; }
            }
            return i;
        }"#;
    assert_eq!(run(source, json!([0])), json!(42));
    assert_eq!(run(source, json!([2])), json!(5));
    assert_eq!(run(source, json!([6])), json!(6));
    assert_eq!(
        run("fn run()->u32{while true limit 0{return 1;}return 7;}", json!([])),
        json!(7)
    );
}

#[test]
fn generic_results_and_result_propagation_use_the_outer_signature() {
    let source = r#"
        fn first<T>(xs:List<T>,fallback:T)->T {for x in xs{return x;}return fallback;}
        fn run(xs:List<u32>)->u32 {return first<u32>(xs,7);}"#;
    assert_eq!(run(source, json!([[9,3]])), json!(9));
    assert_eq!(run(source, json!([[]])), json!(7));
    let source = r#"
        fn run(xs:List<Result<u32,u32>>)->Result<u32,u32>{
            for item in xs {
                let value=item?;
                if value>1 {return Ok(value);}
            }
            return Ok(0);
        }"#;
    assert_eq!(run(source, json!([[{"Ok":2},{"Err":4}]])), json!({"Ok":2}));
    assert_eq!(run(source, json!([[{"Err":4},{"Ok":2}]])), json!({"Err":4}));
}

#[test]
fn implicit_error_crosses_a_while_and_a_list_loop() {
    let source = r#"
        fn run(xs:List<Result<u32,u32>>)->Result<u32,u32>{
            var total:u32=0;
            for item in xs {
                var i:u32=0;
                while i<2 limit 3 {
                    let value=item?;
                    total=total+value;
                    i=i+1;
                }
                total=total+1;
            }
            return Ok(total);
        }"#;
    assert_eq!(run(source, json!([[{"Ok":2},{"Ok":3}]])), json!({"Ok":12}));
    assert_eq!(run(source, json!([[{"Ok":2},{"Err":3}]])), json!({"Err":3}));
}

#[test]
fn affine_state_can_be_consumed_on_either_exit() {
    let source = r#"
        fn run(xs:List<u32>)->List<u32>{
            var words:Buffer<u32>=Buffer.empty();
            for x in xs {
                words=words.push(x);
                if x==2 {return words.freeze();}
            }
            return words.freeze();
        }"#;
    assert_eq!(run(source, json!([[1,2,3]])), json!([1,2]));
    assert_eq!(run(source, json!([[1,3]])), json!([1,3]));
}

#[test]
fn carried_owners_resume_together_on_miss_and_retire_on_hit() {
    let source = r#"
        fn run(xs:List<u32>)->List<u32>{
            var seen:Map<u32,u32>=Map.empty();
            var words:Buffer<u32>=Buffer.empty();
            seen=seen.set(9,42);
            for x in xs {
                if seen.contains(x) {return words.push(seen.get_or(x,0)).freeze();}
                words=words.push(x);
                seen=seen.set(x,x+1);
            }
            seen=seen.set(6,8);
            return words.push(seen.get_or(9,0)).push(seen.get_or(3,0)).push(seen.len()).freeze();
        }"#;
    assert_eq!(run(source, json!([[]])), json!([42,0,2]));
    assert_eq!(run(source, json!([[3,2]])), json!([3,2,42,4,4]));
    assert_eq!(run(source, json!([[3,2,3,9]])), json!([3,2,4]));
}

#[test]
fn borrowed_while_condition_and_nested_buffer_return() {
    let source = r#"
        fn run(n:u32)->List<u32>{
            var words:Buffer<u32>=Buffer.empty();
            while words.len()<n limit 4 {
                let index=words.len();
                for i in 1..3 {
                    words=words.push(index+i);
                    if index==2 {return words.freeze();}
                }
            }
            return words.push(99).freeze();
        }"#;
    assert_eq!(run(source, json!([0])), json!([99]));
    assert_eq!(run(source, json!([2])), json!([1,2,99]));
    assert_eq!(run(source, json!([4])), json!([1,2,3]));
}

#[test]
fn control_flow_still_checks_types_ownership_bounds_and_effects() {
    for source in [
        "fn run()->u32{for i in 0..0{return false;}return 1;}",
        "fn run()->u32{for i in 0..1{return i;}}",
        "fn run()->u32{for i in 0..1{return i;return 7;}return 2;}",
        "fn run()->u32{for i in 0..65537{return i;}return 0;}",
        "fn run()->u32{while true limit 65537{return 1;}return 0;}",
        "fn run()->u32{for i in 0..2{if i==0{emit seen(i);}return i;}return 0;}",
        "fn run()->List<u32>{var b:Buffer<u32>=Buffer.empty();
         while length(b.freeze())>0 limit 2{return [0];}return b.freeze();}",
        "change run()->u32{for i in 0..1{return i;}return 0;}",
        "query run()->u32{while true limit 1{return 1;}return 0;}",
        "fn run(xs:List<u32>)->List<u32>{var b:Buffer<u32>=Buffer.empty();
         for x in xs{let a=b.freeze();if x==0{return b.freeze();}}return b.freeze();}",
    ] {
        assert!(checked(source).is_err(), "accepted {source}");
    }
}

#[test]
fn source_accepts_the_full_checked_expression_depth() {
    use ink_core::{core::{CheckedModule, MAX_EXPRESSION_DEPTH}, syntax};
    let nested = |depth: usize| {
        format!(
            "module Depth;fn id(x:u32)->u32{{return x;}}fn run(x:u32)->u32{{return {}x{};}}",
            "id(".repeat(depth),
            ")".repeat(depth),
        )
    };
    let p = syntax::parse(&nested(MAX_EXPRESSION_DEPTH)).unwrap();
    CheckedModule::from_source(p).unwrap();
    let over = syntax::parse(&nested(MAX_EXPRESSION_DEPTH + 1))
        .and_then(CheckedModule::from_source);
    assert!(over.is_err());
}
