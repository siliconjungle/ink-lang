use ink_core::snapshot_wire::{
    decode, encode, table_bytes, Event, Layout, Limits, Logical, Schema,
};
use serde_json::{json, Value};

fn tag(name: &str, value: Value) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert(name.to_owned(), value);
    Value::Object(obj)
}

fn example(t: Schema, v: Value) -> (Layout, Logical) {
    let layout = Layout {
        program: [13; 32],
        schema: [21; 32],
        roots: vec![("Rows".into(), Schema::U32, t.clone())],
        events: vec![("Changed".into(), t)],
    };
    let logical = Logical {
        version: 2,
        tables: vec![vec![(json!(3), v.clone())]],
        outbox: vec![Event {
            commit: 2,
            position: 0,
            channel: 0,
            value: v,
        }],
    };
    (layout, logical)
}

#[test]
fn entire_depth_allowance_is_available_to_rows_and_events() {
    let limits = Limits::default();
    let mut t = Schema::U32;
    let mut v = json!(u32::MAX);
    for i in 0..limits.depth {
        (t, v) = match i % 4 {
            0 => (Schema::Option(Box::new(t)), tag("Some", v)),
            1 => (Schema::List(Box::new(t)), Value::Array(vec![v])),
            2 => (Schema::Record(vec![("child".into(), t)]), tag("child", v)),
            _ => (
                Schema::Result(Box::new(Schema::Unit), Box::new(t)),
                tag("Err", v),
            ),
        };
    }
    let (layout, logical) = example(t, v);
    let bytes = encode(&layout, &logical, limits).unwrap();
    assert_eq!(
        bytes.len() - 84 - 32,
        u64::from_le_bytes(bytes[76..84].try_into().unwrap()) as usize
    );
    let exact = Limits {
        bytes: bytes.len(),
        values: 1 + 2 * (limits.depth + 1),
        ..limits
    };
    assert_eq!(decode(&layout, &bytes, exact).unwrap(), logical);
    assert_eq!(encode(&layout, &logical, exact).unwrap(), bytes);
    for reject in [
        Limits {
            depth: exact.depth - 1,
            ..exact
        },
        Limits {
            values: exact.values - 1,
            ..exact
        },
        Limits {
            bytes: exact.bytes - 1,
            ..exact
        },
    ] {
        assert!(decode(&layout, &bytes, reject).is_err());
        assert!(encode(&layout, &logical, reject).is_err());
    }
}

#[test]
fn nested_bindings_restore_outer_scope_before_visiting_the_next_field() {
    use Schema::*;
    let reference = || Option(Box::new(Ref("Node".into())));
    let node = |nested, next| Record(vec![("first".into(), nested), ("next".into(), next)]);
    let bound = Bind(
        "Node".into(),
        Box::new(node(
            Bind("Node".into(), Box::new(reference())),
            reference(),
        )),
    );
    // The inner binding is a chain of options. The outer one is a record.
    let none = || Option(Box::new(Unit));
    let expanded = node(
        Option(Box::new(none())),
        Option(Box::new(node(none(), none()))),
    );
    let value = json!({"first":{"Some":{"None":null}},"next":{"Some":{"first":{"None":null},"next":{"None":null}}}});
    let (layout, mut logical) = example(bound, value);
    let row = logical.tables[0][0].1.clone();
    logical.tables[0].push((json!(8), row));
    let mut plain = layout.clone();
    plain.roots[0].2 = expanded.clone();
    plain.events[0].1 = expanded;
    let limits = Limits::default();
    let bytes = encode(&layout, &logical, limits).unwrap();
    assert_eq!(bytes, encode(&plain, &logical, limits).unwrap());
    assert_eq!(logical, decode(&layout, &bytes, limits).unwrap());
    assert_eq!(logical, decode(&plain, &bytes, limits).unwrap());
}

#[test]
fn wide_collections_keep_their_exact_budget_and_check_bytes_before_the_next_child() {
    use Schema::*;
    let list = List(Box::new(U32));
    let rows = vec![(
        json!(7),
        Value::Array((0..16384).map(Value::from).collect()),
    )];
    let limits = Limits {
        bytes: 8 + 4 + 8 + 16384 * 4,
        values: 16386,
        depth: 1,
    };
    let bytes = table_bytes(&U32, &list, &rows, limits).unwrap();
    assert_eq!(bytes.len(), limits.bytes);
    assert_eq!(&bytes[16..24], &[0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(&bytes[24..28], &1u32.to_le_bytes());
    let invalid = vec![(json!(7), json!([1, false]))];
    let err = table_bytes(
        &U32,
        &list,
        &invalid,
        Limits {
            bytes: 23,
            ..limits
        },
    )
    .unwrap_err();
    assert!(err.contains("byte limit"), "{err}");
    assert!(table_bytes(&U32, &list, &invalid, limits)
        .unwrap_err()
        .contains("expected u32"));
}
