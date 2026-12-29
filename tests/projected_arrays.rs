use serde_json::json;
use verified_language::{core::CheckedModule, stateful::{Runtime,Value}, syntax};
#[path = "support/parity.rs"]
mod parity;

#[test]
fn projected_arrays_preserve_order_bits_effects_rollback_and_checkpoints() {
    let source=include_str!("fixtures/projected-arrays.ink");
    let module=CheckedModule::from_source(syntax::parse(source).unwrap()).unwrap();
    let mut reference=Runtime::from_checked(&module).unwrap();
    let singles=[0u32,0x80000000,1,0x7f7fffff,0x7f800000,0xff800000,0x7fa12345,0xffc12345];
    let doubles=[0u64,1<<63,1,0x7fefffffffffffff,0x7ff0000000000000,0xfff0000000000000,0x7ff0000000001234,0xfff8000000004321];
    let mut steps=vec![];let mut expected=vec![];let mut count=0u32;let mut last=[0u64;5];
    for (i,single) in singles.into_iter().enumerate() {
        let wide=doubles[i];
        for index in [0u32,1,2,u32::MAX] {
            for reject in [false,true] {
                let first=count.wrapping_add(1);
                let second=first.wrapping_mul(10).wrapping_add(2);
                let third=second.wrapping_mul(10).wrapping_add(3);
                let args=json!([index,{"F32Bits":single},{"F64Bits":wide.to_string()},reject]);
                let before=reference.checkpoint_portable().unwrap();
                let reply=reference.invoke_json("step",&args).unwrap();
                let snapshot=reference.checkpoint_portable().unwrap();
                if reject {
                    assert_eq!(before,snapshot);
                    assert!(matches!(&reply.result,Value::Result(false,_)));
                    assert_eq!(reply.json()["events"].as_array().unwrap().len(),0);
                } else {
                    count=third;
                    let Value::Result(true,cell)=&reply.result else{panic!("successful result")};
                    let want=match index {
                        0=>[0x80000000u64,1<<63,first.into(),first.into(),1],
                        1=>[0x7fa12345u64,0x7ff0000000001234,first.wrapping_add(1).into(),first.into(),2],
                        _=>[single.into(),wide,third.into(),third.into(),99],
                    };
                    last=want;
                    let Value::Record(_,fields)=cell.as_ref() else{panic!("cell record")};
                    assert_eq!(fields["value"],Value::F32(want[0] as u32));
                    assert_eq!(fields["wide"],Value::F64(want[1]));
                    assert_eq!(fields["tag"],Value::U32(want[2] as u32));
                    assert_eq!(fields["rows"],Value::List(vec![Value::U32(want[3] as u32),Value::U32(want[4] as u32)]));
                    let packet=reply.json();let events=packet["events"].as_array().unwrap();
                    assert_eq!(events.len(),3);
                    assert_eq!(events.iter().map(|e|e["value"].as_u64().unwrap()).collect::<Vec<_>>(),vec![first as u64,second as u64,third as u64]);
                }
                expected.push(json!({"reply":{"outcome":reply.json()},"snapshot":snapshot}));
                steps.push(json!({"call":"step","args":args}));steps.push(json!({"restore":snapshot}));
                let reply=reference.invoke_json("count_calls",&json!([])).unwrap();
                assert_eq!(reply.result,Value::U32(count));
                let snapshot=reference.checkpoint_portable().unwrap();
                expected.push(json!({"reply":{"outcome":reply.json()},"snapshot":snapshot}));
                steps.push(json!({"call":"count_calls","args":[]}));steps.push(json!({"restore":snapshot}));
                let reply=reference.invoke_json("last_bits",&json!([])).unwrap();
                assert_eq!(reply.result,Value::List(last.into_iter().map(Value::U64).collect()));
                let snapshot=reference.checkpoint_portable().unwrap();
                // Only the second element comes from a JavaScript binary64 Number.
                // The F32 word, tags and row values must match the reference exactly.
                expected.push(json!({"reply":{"outcome":reply.json()},"snapshot":snapshot,
                    "nativeNumberWords":{"f64Indices":[1]}}));
                steps.push(json!({"call":"last_bits","args":[]}));steps.push(json!({"restore":snapshot}));
            }
        }
    }
    assert_eq!(expected.len(),192);
    parity::conformance_checked("projected-arrays",&module,source,steps,expected);
}
