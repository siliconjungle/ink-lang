use serde_json::{json, Value};
use verified_language::{core::CheckedModule, eval, modules, stateful::Runtime};
#[path = "support/parity.rs"]
mod parity;

fn call(m: &CheckedModule, name: &str, args: &Value) -> Value {
    let p = m.program();
    let f = p.functions.iter().find(|f| f.name == name).unwrap();
    let values = args
        .as_array()
        .unwrap()
        .iter()
        .zip(&f.params)
        .map(|(v, (_, t))| eval::Value::from_program_json(v, t, p).unwrap())
        .collect();
    eval::call(p, name, values, &mut 10_000_000).unwrap().json()
}

#[test]
fn fixed_vectors_budgets_and_failures_across_targets() {
    let source = include_str!("../examples/generation.ink");
    let m = CheckedModule::from_source(modules::load("examples/generation.ink").unwrap().program)
        .unwrap();
    let runtime = Runtime::new(m.program().clone()).unwrap();
    let mut steps = vec![];
    let mut replies = vec![];
    let mut record = |name: &str, args: Value| {
        let v = call(&m, name, &args);
        let gpu = matches!(name, "word" | "space");
        steps.push(json!({"pure":name,"args":args,"expect_gpu":gpu}));
        replies
            .push(json!({"reply":{"value":v},"snapshot":runtime.checkpoint_portable().unwrap()}));
        v
    };
    assert_eq!(record("word", json!([0, 0])), 2462723854u32);
    assert_eq!(record("stream", json!([9, "Δ"])), 2215875244u32);
    assert_ne!(
        record("stream", json!([9, "a"])),
        record("stream", json!([9, "a\0"]))
    );
    assert_eq!(record("space", json!([7, u32::MAX, 10, 42])), 2133655591u32);
    assert_eq!(record("pick", json!([7, 2, [0, 7, 3]])), json!({"Some":2}));
    assert_eq!(
        record("sample", json!([5, 12, 6])),
        json!({"Some":[2,4,6,0,8,5]})
    );
    assert_eq!(record("sample", json!([0, 0, 0])), json!({"Some":[]}));
    assert_eq!(record("below", json!([42, 9, 1])), json!({"Some":0}));
    for (name, args) in [
        ("below", json!([0, 0, 0])),
        ("pick", json!([7, 0, []])),
        ("pick", json!([7, 0, [0, 0]])),
        ("pick", json!([7, 0, [u32::MAX, 1]])),
        ("sample", json!([0, 1, 2])),
        ("sample", json!([0, u32::MAX, 1])),
        ("select", json!([4097, 3])),
        ("select", json!([3, 65])),
    ] {
        assert_eq!(record(name, args), json!({"None":null}));
    }
    for bound in [3u32, 127, 2147483649, u32::MAX] {
        let value = record("below", json!([u32::MAX, u32::MAX, bound]));
        assert!(value["Some"].as_u64().unwrap() < bound as u64);
    }
    let result = record("select", json!([5, 3]));
    let scores = &result["Some"]["scores"];
    assert_eq!(scores[1]["missed"], json!([10]));
    assert_eq!(scores[1]["valid"], false);
    assert_eq!(scores[4]["shape_ok"], false);
    let best = &result["Some"]["ranked"];
    assert_eq!(best[0]["key"], 4);
    assert_eq!(best[0]["points"], 1u64 << 32);
    assert_eq!(best[1]["key"], 8);
    assert_eq!(best[2]["key"], 9);
    assert_eq!(record("select", json!([2, 1]))["Some"]["truncated"], true);
    assert_eq!(record("select", json!([0, 1]))["Some"]["ranked"], json!([]));
    assert_eq!(
        record("reserve", json!([12, 1, 17])),
        json!({"parent":{"remaining":0,"depth":1},"child":{"remaining":12,"depth":0}})
    );
    assert_eq!(
        record("reserve", json!([12, 0, 17]))["child"]["remaining"],
        0
    );
    parity::conformance_checked("generation-library-parity", &m, source, steps, replies);
}

#[test]
fn samples_are_permutations_and_prefix_stable() {
    let m = CheckedModule::from_source(modules::load("examples/generation.ink").unwrap().program)
        .unwrap();
    for seed in 0..24 {
        let full = call(&m, "sample", &json!([seed, 17, 17]));
        let short = call(&m, "sample", &json!([seed, 17, 5]));
        let mut picks: Vec<u32> = serde_json::from_value(full["Some"].clone()).unwrap();
        assert_eq!(short["Some"], json!(&picks[..5]));
        picks.sort();
        assert_eq!(picks, (0..17).collect::<Vec<_>>());
        assert_eq!(
            call(&m, "pick", &json!([seed, 0, [0, u32::MAX, 0]])),
            json!({"Some":1})
        );
    }
}
