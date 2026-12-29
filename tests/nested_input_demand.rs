use serde_json::{json, Value};
use verified_language::{core::CheckedModule, eval, stateful::Runtime, syntax};
#[path = "support/parity.rs"]
mod parity;

const SOURCE: &str = r#"module nested_demand;
record Detail{key:u32,weight:f64,padding:f64,}
record Row{detail:Detail,items:List<Detail>,unused:f64,}
fn direct(r:Row)->u32{return r.detail.key;}
fn rows(xs:List<Row>)->u32{return sum(xs.map(fn(r)=>r.detail.key));}
fn items(r:Row)->u32{return sum(r.items.map(fn(d)=>d.key));}
fn weight(r:Row)->f64{return r.detail.weight;}
fn bits(r:Row)->u64{return f64_bits(r.detail.weight);}
fn escaped(r:Row)->Detail{return r.detail;}
fn numeric(xs:List<f32>)->List<f32>{return xs.map(fn(x)=>x*x+0.5);}
"#;

#[test]
fn nested_borrowed_observations_match_complete_reference_histories() {
    let module = CheckedModule::from_source(syntax::parse(SOURCE).unwrap()).unwrap();
    let program = module.program();
    let snapshot = Runtime::from_checked(&module).unwrap().checkpoint_portable().unwrap();
    let mut steps = Vec::new();
    let mut expected = Vec::new();
    let mut push = |name: &str, args: Value, gpu: bool| {
        let function = program.functions.iter().find(|f| f.name == name).unwrap();
        let values = args.as_array().unwrap().iter().zip(&function.params)
            .map(|(v, (_, t))| eval::Value::from_program_json(v, t, program).unwrap()).collect();
        let result = eval::call(program, name, values, &mut 1_000_000).unwrap();
        steps.push(json!({"pure":name,"args":args,"expect_gpu":gpu}));
        // Only this pure entry explicitly returns the words of native Numbers.
        let mut observation = json!({"reply":{"value":result.json()},"snapshot":snapshot});
        if name == "bits" {
            observation["nativeNumberWords"] = json!("f64");
        }
        expected.push(observation);
    };
    for bits in [0u64, 1<<63, 0x7ff0000000000000, 0xfff0000000000000,
                 0x7ff8000000000042, 0x7ff0000000000001, 0x3ff4000000000000] {
        let detail = json!({"key":7,"weight":{"F64Bits":bits.to_string()},"padding":12.5});
        for count in [0usize, 1, 7] {
            let row = json!({"detail":detail,"items":vec![detail.clone();count],"unused":3.5});
            for name in ["direct", "items", "weight", "bits", "escaped"] {
                push(name, json!([row]), false);
            }
            push("rows", json!([vec![row;count]]), false);
        }
    }
    // Binary64 histories use host execution. This separate eligible F32 kernel
    // requires actual device dispatch when INK_TEST_WGPU enables that host.
    push("numeric", json!([[0.0,0.5,1.0]]), true);
    parity::conformance_checked("nested-input-demand", &module, SOURCE, steps, expected);
}
