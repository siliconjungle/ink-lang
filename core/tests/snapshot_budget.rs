use ink_core::{snapshot, syntax};

fn layout_with_roots(roots: u32) -> Result<ink_core::snapshot_wire::Layout, String> {
    let mut source = String::from("module m;\n");
    // Each root has one key plus a complete binary tree with 65,536
    // scalar leaves and 65,535 record nodes. The source itself stays small.
    for i in 0..16 {
        let child = if i == 15 {
            "u64".into()
        } else {
            format!("R{}", i + 1)
        };
        source.push_str(&format!("record R{i} {{ a: {child}, b: {child}, }}\n"));
    }
    for i in 0..roots {
        source.push_str(&format!("state S{i}: Table<u64, R0> = Table.empty();\n"));
    }
    snapshot::layout(&syntax::parse(&source)?)
}

#[test]
fn expanded_budget_is_inclusive_and_shared_by_all_roots() {
    assert_eq!(layout_with_roots(2).unwrap().roots.len(), 2);
    let err = layout_with_roots(3).unwrap_err();
    assert!(err.contains("snapshot schema size limit"), "{err}");
}
