use ink_core::{
    core::CheckedModule,
    eval::{call_checked, Value::*},
    syntax::parse,
};
#[test]
fn shadowing_and_capture_weight_preserve_expression_fuel() {
    let p = parse(
        r#"
module Captures;
fn chain(xs:List<u32>,ys:List<u32>,pick:Bool)->u32{
    let first=xs.at_or(0,0);
    let xs=if pick {ys} else {xs};
    let shifted=xs.map(fn(x)=>x+first);
    let first=shifted.at_or(0,first);
    let ys=shifted.map(fn(first)=>first+2);
    return first+ys.at_or(1,0);
}
fn repeated(xs:List<u32>)->u32{
    let xs=xs;
    let ys=xs;
    let xs=ys;
    let xs=xs;
    return length(xs);
}
fn unused(xs:List<u32>)->u32{
    let x:u32=1;
    let xs:List<u32>=[x,x];
    let x:u32=2;
    return length(xs)+x;
}
fn suffix(xs:List<u32>)->u32{
    let x:u32=1;
    let y:u32=2;
    let z:u32=3;
    return length(xs)+x+y+z;
}
"#,
    )
    .unwrap();
    let m = CheckedModule::from_source(p).unwrap();
    let xs = List(vec![U32(2), U32(3), U32(7)]);
    let ys = List(vec![U32(10), U32(20)]);
    let ws = List((0..2048).map(U32).collect());
    // Values and minimum interpreter fuel from the previous evaluator. The
    // independent Wasm host charges actual work and can legitimately get cheaper.
    for (f, args, expected, cost) in [
        ("chain", vec![xs.clone(), ys.clone(), Bool(true)], 36, 48u64),
        ("chain", vec![xs.clone(), ys.clone(), Bool(false)], 11, 58),
        ("chain", vec![List(vec![]), ys.clone(), Bool(false)], 0, 28),
        ("repeated", vec![xs.clone()], 3, 25),
        ("unused", vec![ws], 4, 16),
        ("suffix", vec![xs], 9, 26),
    ] {
        let mut fuel = cost;
        let result = call_checked(&m, f, args.clone(), &mut fuel).unwrap();
        assert_eq!(result, U32(expected));
        assert_eq!(fuel, 0);
        assert!(call_checked(&m, f, args, &mut (cost - 1))
            .unwrap_err()
            .contains("budget exhausted"));
    }
}

#[test]
fn free_uses_agree_with_an_independent_lexical_walk() {
    use ink_core::{analysis::free_variables, core::Expr};
    use std::collections::BTreeSet;

    // Derive the set from each subtree independently. The initializer can
    // contain a free use of the very name being introduced.
    fn expected(term: &Expr) -> BTreeSet<String> {
        match term {
            Expr::Var(name) => BTreeSet::from([name.clone()]),
            Expr::Lambda(name, body) => {
                let mut xs = expected(body);
                xs.remove(name);
                xs
            }
            Expr::Let(name, _, init, body) => {
                let mut xs = expected(body);
                xs.remove(name);
                xs.extend(expected(init));
                xs
            }
            Expr::Binary(_, a, b) => expected(a).union(&expected(b)).cloned().collect(),
            Expr::Call(_, xs) => xs.iter().flat_map(expected).collect(),
            Expr::Method(base, _, args) => {
                let mut names = expected(base);
                names.extend(args.iter().flat_map(expected));
                names
            }
            Expr::Neg(x) | Expr::Try(x) | Expr::Field(x, _) => expected(x),
            Expr::Record(_, fields) => fields.iter().flat_map(|(_, x)| expected(x)).collect(),
            Expr::Num(_)
            | Expr::Unit
            | Expr::Bool(_)
            | Expr::String(_)
            | Expr::Float(_)
            | Expr::Double(_) => BTreeSet::new(),
        }
    }
    fn term(seed: &mut u32, depth: u32) -> Expr {
        *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let name = format!("x{}", (*seed >> 5) % 5);
        if depth == 0 {
            return Expr::Var(name);
        }
        match *seed % 11 {
            0 => Expr::Lambda(name, Box::new(term(seed, depth - 1))),
            1 | 2 => Expr::Let(
                name,
                None,
                Box::new(term(seed, depth - 1)),
                Box::new(term(seed, depth - 1)),
            ),
            3 => Expr::Binary(
                "+".into(),
                Box::new(term(seed, depth - 1)),
                Box::new(term(seed, depth - 1)),
            ),
            4 => Expr::Method(
                Box::new(term(seed, depth - 1)),
                name,
                vec![term(seed, depth - 1)],
            ),
            5 => Expr::Field(Box::new(term(seed, depth - 1)), name),
            6 => Expr::Try(Box::new(term(seed, depth - 1))),
            7 => Expr::Neg(Box::new(term(seed, depth - 1))),
            8 => Expr::Record(name.clone(), vec![(name, term(seed, depth - 1))]),
            9 => Expr::Unit,
            _ => Expr::Call(
                "f".into(),
                vec![
                    term(seed, depth - 1),
                    term(seed, depth - 1),
                    term(seed, depth - 1),
                ],
            ),
        }
    }
    for mut seed in 0..1024 {
        let e = term(&mut seed, 6);
        assert_eq!(free_variables(&e), expected(&e));
    }
}

fn long_block(n: usize, tail: &str) -> String {
    let mut text = String::from("module Block;fn step(v0:u32)->u32{\n");
    for i in 1..=n {
        text.push_str(&format!("let v{i}:u32=v{}+1;\n", i - 1));
    }
    text.push_str(tail);
    text.push('}');
    text
}

#[test]
fn straight_line_blocks_round_trip_at_the_limit() {
    use ink_core::core::MAX_LEADING_BINDINGS as MAX;
    for n in [1, 28, 31, 32, 48, 64, MAX - 1, MAX] {
        let source = long_block(n, &format!("return (((v{n}+1)+1)+1)+1;"));
        let module = CheckedModule::from_source(parse(&source).unwrap()).unwrap();
        let bytes = module.bytes().unwrap();
        let checked = CheckedModule::from_bytes(&bytes).unwrap();
        assert_eq!(checked.identity().unwrap(), module.identity().unwrap());
        assert_eq!(checked.bytes().unwrap(), bytes);
        assert_eq!(
            call_checked(&checked, "step", vec![U32(2)], &mut 100000).unwrap(),
            U32(n as u32 + 6)
        );
        let (same, reused) = checked.recheck(checked.program().clone()).unwrap();
        assert_eq!(reused, 1);
        assert_eq!(same.bytes().unwrap(), bytes);
    }
}

#[test]
fn a_sequential_allowance_never_restarts_in_a_nested_expression() {
    use ink_core::core::{Expr, MAX_LEADING_BINDINGS as MAX};
    fn denied(source: String, part: &str) {
        let detail = CheckedModule::from_source(parse(&source).unwrap())
            .err()
            .unwrap();
        assert!(detail.contains(part), "{detail}");
    }
    denied(long_block(MAX + 1, "return v0;"), "leading binding limit");
    // The prefix still leaves room for a useful final expression, even
    // when carrying the maximum number of leading sequential bindings.
    let body = |n| long_block(MAX, &format!("return v0{};", "+1".repeat(n)));
    let valid = CheckedModule::from_source(parse(&body(24)).unwrap()).unwrap();
    let checked = CheckedModule::from_bytes(&valid.bytes().unwrap()).unwrap();
    assert_eq!(call_checked(&checked, "step", vec![U32(7)], &mut 100000).unwrap(), U32(31));
    denied(body(25), "nesting limit exceeded in function step");
    denied(
        long_block(MAX - 1, "let bad:Bool=7;return v0;"),
        "let binding type mismatch",
    );
    let mut p = parse(&long_block(MAX, "return v0;")).unwrap();
    let nested = p.functions[0].body.clone();
    p.functions[0].body = Expr::Call(
        "choose".into(),
        vec![Expr::Bool(true), Expr::Num(1), nested],
    );
    assert!(CheckedModule::from_source(p)
        .err()
        .unwrap()
        .contains("nesting limit"));
}

#[test]
fn longest_prefix_with_nested_records_keeps_json_depth_headroom() {
    // A record introduces additional JSON levels for its field pairs.
    let bindings = ink_core::core::MAX_LEADING_BINDINGS;
    let full = long_block(bindings, &format!("return v{bindings};"));
    let mut p = parse(&full).unwrap();
    use ink_core::core::{Expr, Type};
    let mut t = Type::U32;
    let mut value = Expr::Var(format!("v{bindings}"));
    for i in 0..24 {
        let name = format!("Box{i}");
        p.records.insert(name.clone(), vec![("value".into(), t)]);
        t = Type::Named(name.clone());
        value = Expr::Record(name, vec![("value".into(), value)]);
    }
    p.functions[0].result = t;
    let mut body = &mut p.functions[0].body;
    while let Expr::Let(_, _, _, next) = body {
        body = next;
    }
    *body = value;
    let m = CheckedModule::from_source(p).unwrap();
    let bytes = m.bytes().unwrap();
    assert_eq!(
        CheckedModule::from_bytes(&bytes).unwrap().bytes().unwrap(),
        bytes
    );
}

#[test]
fn nested_records_in_callbacks_keep_lexical_scopes_and_fuel() {
    let m = CheckedModule::from_source(
        parse(
            r#"
module Nested;
record Point {id:u32,values:List<u32>,}
fn weigh(points:List<Point>,use_first:Bool)->List<u32>{
    let spare:Point=Point{id:9,values:[4,5,6]};
    let first:Point=points.at_or(0,spare);
    let chosen:Point=choose(use_first,first,spare);
    let spare:List<u32>=chosen.values;
    let first:List<u32>=points.map(fn(p)=>choose(
        (p.id==chosen.id || length(p.values)==0) && use_first,
        spare.at_or(0,0),p.values.at_or(1,0)));
    let chosen:List<u32>=first.map(fn(first)=>first+chosen.id);
    return chosen;
}
"#,
        )
        .unwrap(),
    )
    .unwrap();
    let points = List(vec![
        Record(
            "Point".into(),
            [
                ("id".into(), U32(5)),
                ("values".into(), List(vec![U32(7), U32(8)])),
            ]
            .into(),
        ),
        Record(
            "Point".into(),
            [("id".into(), U32(2)), ("values".into(), List(vec![]))].into(),
        ),
        Record(
            "Point".into(),
            [
                ("id".into(), U32(3)),
                ("values".into(), List(vec![U32(9), U32(17)])),
            ]
            .into(),
        ),
    ]);
    // Minimum language fuel recorded on the owning reference evaluator.
    for (args, expected, cost) in [
        (vec![points.clone(), Bool(true)], vec![12, 12, 22], 199u64),
        (vec![points, Bool(false)], vec![17, 9, 26], 215),
        (vec![List(vec![]), Bool(false)], vec![], 67),
    ] {
        for cap in 0..cost {
            let mut budget = cap;
            assert!(call_checked(&m, "weigh", args.clone(), &mut budget)
                .unwrap_err()
                .contains("budget exhausted"));
            // The list of records is charged together, without changing an
            // insufficient remainder during that charge.
            if cost > 100 && (8..20).contains(&cap) {
                assert_eq!(budget, cap - 7);
            }
        }
        let mut budget = cost;
        assert_eq!(
            call_checked(&m, "weigh", args, &mut budget).unwrap(),
            List(expected.into_iter().map(U32).collect())
        );
        assert_eq!(budget, 0);
    }
}
