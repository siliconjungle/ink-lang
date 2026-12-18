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
            _ => unreachable!(),
        }
    }
    fn term(seed: &mut u32, depth: u32) -> Expr {
        *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let name = format!("x{}", (*seed >> 5) % 5);
        if depth == 0 {
            return Expr::Var(name);
        }
        match *seed % 5 {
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
    for mut seed in 0..384 {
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
    for n in [1, 28, 31, 32, MAX - 1, MAX] {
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
    denied(
        long_block(MAX, "return ((((v0+1)+1)+1)+1)+1;"),
        "nesting limit",
    );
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
    let full = long_block(48, "return v48;");
    let mut p = parse(&full).unwrap();
    use ink_core::core::{Expr, Type};
    let mut t = Type::U32;
    let mut value = Expr::Var("v48".into());
    for i in 0..4 {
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
