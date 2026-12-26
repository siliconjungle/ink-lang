use ink_core::core::{CheckedModule, Expr, Function, Program, Type};

fn functions(count: usize) -> Vec<Function> {
    (0..count)
        .map(|index| Function {
            name: format!("entry_{index}"),
            params: Vec::new(),
            result: Type::U64,
            body: Expr::Num(index as u64),
        })
        .collect()
}

#[test]
fn composed_modules_have_a_bounded_declaration_budget() {
    let max_declarations = ink_core::core::MAX_DECLARATIONS;
    assert!(max_declarations >= 131_072);
    let module = CheckedModule::from_source(Program {
        module: "Composed".into(),
        functions: functions(max_declarations),
        ..Program::default()
    })
    .unwrap();
    let restored = CheckedModule::from_bytes(&module.bytes().unwrap()).unwrap();
    assert_eq!(restored.program().functions.len(), max_declarations);

    let exceeded = Program {
        module: "TooMany".into(),
        functions: functions(max_declarations + 1),
        ..Program::default()
    };
    assert_eq!(
        CheckedModule::from_source(exceeded).unwrap_err(),
        "core declaration limit exceeded"
    );
}

#[test]
fn namespace_expansion_and_many_imported_records_have_distinct_bounds() {
    use ink_core::syntax::{parse_surface, MAX_SOURCE_BYTES};
    let expanded = format!("module entry;\n//{}", "x".repeat(1_100_000));
    let records = (0..2000).map(|i| format!("record_{i}"));
    assert!(parse_surface(&expanded, records).is_ok());
    let too_many = (0..=ink_core::core::MAX_DECLARATIONS).map(|i| format!("record_{i}"));
    assert!(parse_surface("module entry;", too_many).is_err());
    let oversized = " ".repeat(MAX_SOURCE_BYTES + 1);
    assert!(parse_surface(&oversized, []).err().unwrap().contains("parser limit"));
}
