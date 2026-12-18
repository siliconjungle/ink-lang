//! Diagnostic replay is deliberately separate from admitting programs.
use ink_core::{
    check, diagnostics,
    syntax::{expression_ranges, parse_surface, Expr},
};

fn observed(text: &str, declaration: &str, expected: &str, which: usize, count: usize) {
    let program = parse_surface(text, []).unwrap().elaborate().unwrap();
    let error = check::check(&program).unwrap_err();
    let payload = serde_json::to_vec(&program).unwrap();
    assert!(diagnostics::locate(&program, "different error").is_none());
    for _ in 0..2 {
        let site = diagnostics::locate(&program, &error).expect(&error);
        assert_eq!(site.declaration, declaration);
        assert_eq!((site.occurrence, site.count), (which, count));
        let ranges = expression_ranges(text, [], site.term.clone()).unwrap();
        assert_eq!(&text[ranges[which].clone()], expected);
        assert_eq!(check::check(&program).unwrap_err(), error);
        assert_eq!(serde_json::to_vec(&program).unwrap(), payload);
    }
}

#[test]
fn variant_methods_explain_the_actual_call_before_checking_callbacks() {
    for (ty, expression, expected) in [
        (
            "Option<u32>",
            "x.unwrap_or(0)",
            "Option.unwrap_or is only available in actions",
        ),
        (
            "Option<u32>",
            "x.ok_or()",
            "Option.ok_or expects one error value",
        ),
        (
            "Option<u32>",
            "x.map_err(1)",
            "unknown Option method 'map_err'",
        ),
        (
            "Result<u32,u32>",
            "x.ok_or(0)",
            "unknown Result method 'ok_or'",
        ),
        (
            "Result<u32,u32>",
            "x.map_err(0)",
            "map_err expects one lambda",
        ),
        ("Option<u32>", "x.map()", "map expects one lambda"),
        (
            "List<u32>",
            "x.size()",
            "unsupported collection method size",
        ),
    ] {
        let source = format!("module Test; fn f(x:{ty})->u32{{return {expression};}}");
        let p = parse_surface(&source, []).unwrap().elaborate().unwrap();
        let error = check::check(&p).unwrap_err();
        assert!(error.contains(expected), "{expression}: {error}");
        observed(&source, "f", expression, 0, 1);
    }
    for source in [
        "module Test; fn f(x:Option<u32>)->u32{return match x {Some(n)=>n,None=>0,};}",
        "module Test; query q(x:Option<u32>)->u32{return x.unwrap_or(0);}",
        "module Test; fn f(x:Result<u32,u32>)->Result<u32,u32>{return x.map_err(fn(e)=>e+1);}",
    ] {
        let p = parse_surface(source, []).unwrap().elaborate().unwrap();
        check::check(&p).unwrap();
    }
}

#[test]
fn reserved_function_names_match_the_checker_and_differ_from_duplicates() {
    let mut p = parse_surface("module Test; fn identity(x:u32)->u32{return x;}", [])
        .unwrap()
        .elaborate()
        .unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for name in check::reserved_function_names() {
        assert!(seen.insert(name), "repeat name {name}");
        p.functions[0].name = name.into();
        let failure = check::check(&p).unwrap_err();
        assert!(
            failure.contains(&format!("reserved function name '{name}'")),
            "{failure}"
        );
    }
    assert!(seen.contains("choose") && !seen.contains("unwrap_or"));
    p.functions[0].name = "identity".into();
    check::check(&p).unwrap();
    p.functions.push(p.functions[0].clone());
    assert_eq!(check::check(&p).unwrap_err(), "duplicate function identity");
}

#[test]
fn tracks_a_whole_operand_argument_or_the_exact_repeated_occurrence() {
    observed(
        "module Test; fn f(x:u32)->Bool{return x+2;}",
        "f",
        "x+2",
        0,
        1,
    );
    observed("module Test; fn expect(x:Bool,y:u32)->u32{return y;} fn g()->u32{return expect(true,((true)));}","g","true",1,2);
    observed(
        "module Test; fn f(x:u32)->u32{let ok=true;let n=x+1;return false;}",
        "f",
        "false",
        0,
        1,
    );
    observed(
        "module Test; fn f()->u32{let n:Bool=7;return 9;}",
        "f",
        "7",
        0,
        1,
    );
    observed("module Test; fn f()->u32{return nope;}", "f", "nope", 0, 1);
    observed(
        "module Test; fn f()->u32{return 0x1_0000_0000;}",
        "f",
        "0x1_0000_0000",
        0,
        1,
    );
}

#[test]
fn tracks_query_change_event_and_keep_expressions() {
    observed(
        "module Test; query foo()->u32{return false;}",
        "foo",
        "false",
        0,
        1,
    );
    observed("module Test; event changed:u32; change update()->u32 emits(changed){emit changed(false);return 3;}","update","false",0,1);
    observed(
        "module Test; keep Cached:u32=false;",
        "Cached",
        "false",
        0,
        1,
    );
}

#[test]
fn concurrent_replays_cannot_share_a_site_or_prior_failure() {
    std::thread::scope(|scope| {
        for n in 0..8 {
            scope.spawn(move || {
                let name = format!("test{n}");
                let s = format!("module M; fn {name}()->u32{{return false;}}");
                observed(&s, &name, "false", 0, 1);
            });
        }
    });
    let ranges = expression_ranges(
        "module M; fn f()->Bool{return ((true));}",
        [],
        Expr::Bool(true),
    )
    .unwrap();
    assert_eq!(ranges.len(), 1);
}

fn mapped(source: &str) -> (ink_core::core::Program, ink_core::origins::SourceMap) {
    use ink_core::{origins::Origins, syntax::parse_with_origins};
    let (surface, parsed) = parse_with_origins(source, []).unwrap();
    let mut declarations = std::collections::BTreeMap::new();
    for clause in source.split_inclusive('}') {
        if let Some(start) = clause.find("fn ") {
            let name = clause[start + 3..].split(['(', '<']).next().unwrap();
            let offset = clause.as_ptr() as usize - source.as_ptr() as usize;
            declarations.insert(name.to_string(), offset..offset + clause.len());
        }
    }
    let mut origins = Origins::default();
    origins
        .register(
            parsed,
            &surface.program,
            &surface.program,
            0,
            &declarations,
            Some,
        )
        .unwrap();
    let plain = surface.clone().elaborate().unwrap();
    let observed = surface.elaborate_observed(&mut origins).unwrap();
    assert_eq!(
        serde_json::to_vec(&observed).unwrap(),
        serde_json::to_vec(&plain).unwrap()
    );
    let map = origins.finish(&plain).unwrap();
    (plain, map)
}

#[test]
fn generated_false_is_distinct_from_both_occurrences_of_the_token() {
    let source = "module D; fn f()->Bool{return !false == ((false));}";
    let (p, map) = mapped(source);
    let mut sites = vec![];
    ink_core::analysis::walk(&p.functions[0].body, |e| {
        if matches!(e, Expr::Bool(false)) {
            let s = map.find(&p, "f", e).unwrap();
            sites.push((s.start, &source[s.start..s.end], s.generated));
        }
    });
    assert_eq!(
        sites,
        vec![
            (source.find("false").unwrap(), "false", false),
            (source.find("!false").unwrap(), "!false", true),
            (source.rfind("false").unwrap(), "false", false)
        ]
    );
}

#[test]
fn specialisations_retain_distinct_call_sites_and_original_template_parameters() {
    let source = "module D; fn id<T>(x:T)->T{return x;} fn g()->u32{return id<u32>(2)+id<u32>(2);}";
    let (p, map) = mapped(source);
    check::check(&p).unwrap();
    let specialised = p
        .functions
        .iter()
        .find(|f| map.template(&f.name) == "id")
        .unwrap();
    let span = map.get(&specialised.name, 0).unwrap();
    assert_eq!(&source[span.start..span.end], "x");
    let g = p.functions.iter().find(|f| f.name == "g").unwrap();
    let mut sites = vec![];
    ink_core::analysis::walk(&g.body, |e| {
        let s = map.find(&p, "g", e).unwrap();
        assert!(!s.generated, "{e:?}");
        if matches!(e, Expr::Call(..)) {
            sites.push(s.start);
        }
    });
    assert_eq!(
        sites,
        vec![
            source.find("id<u32>").unwrap(),
            source.rfind("id<u32>").unwrap()
        ]
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn observed_calls_keep_exact_results_fuel_branch_selection_and_recording_limits() {
    use ink_core::{
        core::CheckedModule,
        eval::{self, Value},
        stateful::trace,
        syntax::parse,
    };
    let program=parse("module D; fn twice(n:u32)->u32{return n+n;} fn run(flag:Bool)->u32{if flag{return twice(4)+twice(4);}return 9;}").unwrap();
    let checked = CheckedModule::from_source(program).unwrap();
    std::thread::scope(|scope| {
        for n in 0..8 {
            let module = &checked;
            scope.spawn(move || {
                let flag = n % 2 == 1;
                for fuel in [1, 5, 10_000] {
                    let (mut a, mut b) = (fuel, fuel);
                    let expected =
                        eval::call_checked(module, "run", vec![Value::Bool(flag)], &mut a);
                    let (observed, record) =
                        trace::call(module, "run", vec![Value::Bool(flag)], &mut b, 100).unwrap();
                    assert_eq!((&observed, b), (&expected, a));
                    assert!(!record.truncated);
                    assert_eq!(record.events[0].end, record.events.len());
                    if fuel == 10_000 {
                        let visits = record
                            .events
                            .iter()
                            .filter(|e| {
                                e.site.declaration.as_ref() == "twice" && e.site.ordinal == 0
                            })
                            .map(|e| e.visit)
                            .collect::<Vec<_>>();
                        assert_eq!(visits, if flag { vec![1, 2] } else { vec![] });
                    }
                    let (result, short) =
                        trace::call(module, "run", vec![Value::Bool(flag)], &mut { fuel }, 1)
                            .unwrap();
                    assert_eq!(result, expected);
                    assert_eq!(short.events.len(), 1);
                    assert_eq!(short.truncated, record.events.len() > 1);
                }
            });
        }
    });
    assert!(trace::call(&checked, "run", vec![], &mut 5, 0).is_err());
    assert!(trace::call(&checked, "run", vec![], &mut 5, trace::MAX_EVENTS + 1).is_err());
}
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn observed_transactions_keep_rollback_outbox_and_checkpoint_bytes() {
    use ink_core::{core::CheckedModule, stateful::Runtime, syntax::parse};
    use serde_json::json;
    let p = parse(
        r#"module T;
        fn next(n:u32)->u32{return n+1;}
        state Count:u32=0;
        event Seen:u32;
        change update(fail:Bool)->Result<Unit,String> reads(Count) writes(Count) emits(Seen){
            Count=next(Count);emit Seen(Count);
            if fail{return Err("rollback");}
            return Ok(());
        }
        query read()->u32 reads(Count){return Count;}"#,
    )
    .unwrap();
    let module = CheckedModule::from_source(p).unwrap();
    let mut a = Runtime::from_checked(&module).unwrap();
    let mut b = Runtime::from_checked(&module).unwrap();
    for fail in [true, false, false, true] {
        let expected = a.invoke_json("update", &json!([fail])).unwrap().json();
        let (value, trace) = b.observe_json("update", &json!([fail]), 200).unwrap();
        assert_eq!(value.unwrap().json(), expected);
        assert_eq!(a.checkpoint().unwrap(), b.checkpoint().unwrap());
        assert_eq!(
            a.checkpoint_portable().unwrap(),
            b.checkpoint_portable().unwrap()
        );
        assert!(trace.events.iter().any(|e| &*e.site.declaration == "next"));
        assert!(trace
            .events
            .iter()
            .any(|e| &*e.site.declaration == "update"));
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn tail_calls_and_lexical_reads_remain_visible_without_recursive_native_frames() {
    use ink_core::{
        core::CheckedModule,
        eval::{self, Value},
        stateful::trace,
        syntax::parse,
    };
    let source="module D; record Pair{v:u32,} fn down(n:u32)->u32{return choose(n>0,down(n-1),n);} fn run(n:u32)->u32{let x=Pair{v:n};let y=x.v;return down(y);}";
    let checked = CheckedModule::from_source(parse(source).unwrap()).unwrap();
    let (mut a, mut b) = (100000, 100000);
    let expected = eval::call_checked(&checked, "run", vec![Value::U32(1000)], &mut a);
    let (actual, trace) =
        trace::call(&checked, "run", vec![Value::U32(1000)], &mut b, 20000).unwrap();
    assert_eq!((expected, a), (actual, b));
    assert!(!trace.truncated);
    assert!(trace
        .events
        .iter()
        .any(|e| e.site.ordinal == 0 && e.visit == 1001 && e.value == Some(0.into())));
    assert!(trace.events.iter().all(|e| e.outcome == "value"));
    assert!(trace
        .events
        .iter()
        .any(|e| e.site.operation == "read" && e.value == Some(serde_json::json!({"v":1000}))));
    assert_eq!(
        trace
            .events
            .iter()
            .filter(|e| e.site.operation == "bind")
            .count(),
        2
    );
    let (error, trace) =
        trace::call(&checked, "run", vec![Value::U32(1000)], &mut 96, 500).unwrap();
    assert!(error.is_err());
    assert!(trace.events.iter().all(|e| e.outcome != "entered"));
    assert_eq!(trace.events[0].outcome, "error");
}

#[test]
fn typed_scalar_arguments_keep_the_wire_validation_boundary() {
    use ink_core::{
        core::{CheckedModule, Type},
        eval::{call_checked, Value},
        syntax::parse,
    };
    let checked=CheckedModule::from_source(parse("module M; fn a(x:u32)->u32{return x;} fn b(x:u64)->u64{return x;} fn c(x:i32)->i32{return x;} fn d(x:Bool)->Bool{return x;}").unwrap()).unwrap();
    for value in [
        Value::U32(0),
        Value::U32(u32::MAX),
        Value::U64(0),
        Value::U64(u64::MAX),
        Value::I32(i32::MIN),
        Value::I32(i32::MAX),
        Value::I32(0),
        Value::Bool(true),
        Value::Bool(false),
        Value::F32(0),
        Value::F64(0),
    ] {
        for (name, t) in [
            ("a", Type::U32),
            ("b", Type::U64),
            ("c", Type::I32),
            ("d", Type::Bool),
        ] {
            let expected = Value::from_program_json(&value.json(), &t, checked.program()).and_then(
                |decoded| {
                    if decoded == value {
                        Ok(decoded)
                    } else {
                        Err("argument type mismatch".into())
                    }
                },
            );
            let got = call_checked(&checked, name, vec![value.clone()], &mut 100);
            assert_eq!(got, expected, "{name} {value:?}");
        }
    }
}
