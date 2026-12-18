use serde_json::json;
use verified_language::{
    core::{CheckedModule, MAX_LEADING_BINDINGS},
    eval,
    stateful::Runtime,
    syntax,
};

#[path = "support/parity.rs"]
mod parity;

fn series(bindings: usize) -> String {
    let mut source = String::from("module Series;fn series(v0:u32)->u32{\n");
    for i in 1..=bindings {
        source.push_str(&format!("let v{i}:u32=v{}+1;\n", i - 1));
    }
    source.push_str(&format!("return v{bindings};}}\n"));
    source
}

#[test]
fn sequential_scope_keeps_wrapping_and_snapshot_parity() {
    let mut source = series(MAX_LEADING_BINDINGS);
    // Tail calls take a separate lowering path. Each initializer must read
    // the previous binding, and only the final value crosses the back edge.
    source.push_str("fn advance(n:u32,x:u32)->u32{\n");
    for _ in 0..MAX_LEADING_BINDINGS {
        source.push_str("let x:u32=x+1;\n");
    }
    source.push_str("return choose(n>0,advance(n-1,x),x);}\n");
    let module = CheckedModule::from_source(syntax::parse(&source).unwrap()).unwrap();
    let module = CheckedModule::from_bytes(&module.bytes().unwrap()).unwrap();
    let runtime = Runtime::from_checked(&module).unwrap();
    let mut steps = Vec::new();
    let mut replies = Vec::new();
    for n in [0, 1, u32::MAX - 20, u32::MAX] {
        let result =
            eval::call_checked(&module, "series", vec![eval::Value::U32(n)], &mut 10000).unwrap();
        assert_eq!(
            result,
            eval::Value::U32(n.wrapping_add(MAX_LEADING_BINDINGS as u32))
        );
        steps.push(json!({"pure":"series","args":[n],"expect_gpu":true}));
        replies.push(json!({"reply":{"value":result.json()},"snapshot":runtime.checkpoint_portable().unwrap()}));
    }
    for (rounds, value) in [(0, u32::MAX), (1, 7), (31, u32::MAX - 20)] {
        let result = eval::call_checked(
            &module,
            "advance",
            vec![eval::Value::U32(rounds), eval::Value::U32(value)],
            &mut 200_000,
        )
        .unwrap();
        let increment = (rounds + 1) * MAX_LEADING_BINDINGS as u32;
        assert_eq!(result, eval::Value::U32(value.wrapping_add(increment)));
        steps.push(json!({"pure":"advance","args":[rounds,value],"cpu_only":true}));
        replies.push(json!({"reply":{"value":result.json()},"snapshot":runtime.checkpoint_portable().unwrap()}));
    }
    parity::conformance_checked("binding-limit-parity", &module, &source, steps, replies);
}

#[test]
#[cfg(ink_bundled_guest)]
fn sandbox_keeps_normal_budgets_on_long_sequences() {
    use verified_language::{
        packages::{Archive, Unit},
        sandbox::{self, Limits, Policy, Session},
    };
    let archive = |n| {
        let unit: Unit = serde_json::from_value(json!({
            "manifest":{"format":1,"name":"sample.bindings","version":"1.0.0",
                "entry":"lib.ink","files":["lib.ink"],"exports":["series"]},
            "sources":{"lib.ink":series(n)}
        }))
        .unwrap();
        Archive::new(unit, Default::default()).unwrap()
    };
    let a = archive(MAX_LEADING_BINDINGS);
    let bytes = serde_json::to_vec(&a).unwrap();
    let mut policy: Policy = serde_json::from_value(json!({
        "package_sha256":a.identity().unwrap(),"entries":{"series":{}}
    }))
    .unwrap();
    let mut s = Session::new(&bytes, policy.clone()).unwrap();
    let before = s.save().clone();
    for n in [0, u32::MAX, 42] {
        let outcome = s.invoke("series", &json!([n])).unwrap();
        assert!(!outcome.committed);
        assert_eq!(
            outcome.result,
            json!(n.wrapping_add(MAX_LEADING_BINDINGS as u32))
        );
        assert_eq!(s.save(), &before);
    }
    policy.limits.call_fuel = 100;
    let mut low = Session::new(&bytes, policy).unwrap();
    assert!(low
        .invoke("series", &json!([1]))
        .unwrap_err()
        .contains("fuel"));
    assert_eq!(low.save(), &before);
    let large = serde_json::to_vec(&archive(MAX_LEADING_BINDINGS + 1)).unwrap();
    assert!(sandbox::inspect(&large, &Limits::default())
        .unwrap_err()
        .contains("binding limit"));
}
