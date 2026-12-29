use ink_core::{
    check,
    core::{Expr, Function, Program, Type},
    local_collections, statecheck,
};

fn row(width: usize) -> (Program, Vec<(String, Expr)>) {
    let mut p = Program::default();
    let mut schema = vec![];
    let mut fields = vec![];
    for i in 0..width {
        let (ty, value) = match i % 2 {
            0 => (Type::U32, Expr::Num(i as u64)),
            _ => (Type::Bool, Expr::Bool(i % 3 == 0)),
        };
        schema.push((format!("item{i}"), ty));
        fields.push((format!("item{i}"), value));
    }
    p.records.insert("Row".into(), schema);
    fields.reverse();
    (p, fields)
}

fn types(p: &Program, fields: Vec<(String, Expr)>) -> [Result<Type, String>; 2] {
    let e = Expr::Record("Row".into(), fields);
    let env = check::Env::new();
    [
        check::infer(&e, &env, p),
        statecheck::expression_type(p, &e, &env),
    ]
}

#[test]
fn unordered_literals_check_each_field_in_its_declared_type() {
    for width in [0, 1, 2, 31, 32, 33, 129, 4096] {
        let (p, fields) = row(width);
        for result in types(&p, fields) {
            assert_eq!(result.unwrap(), Type::Named("Row".into()));
        }
    }
}

#[test]
fn the_first_source_error_wins_even_for_wide_records() {
    for width in [2, 31, 32, 33, 65, 512] {
        let (p, mut fields) = row(width);
        let last = width - 1;
        // Repeat the highest schema position, including the top bit.
        fields[last] = fields[0].clone();
        let [pure, state] = types(&p, fields.clone());
        assert_eq!(pure.unwrap_err(), "duplicate record field");
        assert_eq!(state.unwrap_err(), format!("duplicate field item{last}"));
        fields[0].1 = Expr::String("bad".into());
        for result in types(&p, fields.clone()) {
            assert!(result.unwrap_err().starts_with("expected "));
        }
        fields[0].0 = "extra".into();
        let [pure, state] = types(&p, fields.clone());
        assert_eq!(pure.unwrap_err(), "unknown record field");
        assert_eq!(state.unwrap_err(), "unknown field extra");
        fields.remove(0);
        let [pure, state] = types(&p, fields);
        assert_eq!(pure.unwrap_err(), "record field count mismatch");
        assert_eq!(state.unwrap_err(), "missing fields for Row");
    }
}

#[test]
fn malformed_schemas_still_resolve_the_first_declaration() {
    for width in [3, 32, 33, 256] {
        let (mut p, mut fields) = row(width);
        p.records.get_mut("Row").unwrap()[1].0 = "item0".into();
        fields.reverse();
        fields[1] = fields[0].clone();
        let [pure, state] = types(&p, fields);
        assert_eq!(pure.unwrap_err(), "duplicate record field");
        assert_eq!(state.unwrap_err(), "duplicate field item0");
    }
}

#[test]
fn fields_are_checked_for_moves_in_literal_order() {
    for width in [2, 32, 33, 100] {
        let (mut p, mut fields) = row(width);
        let owned = Type::Buffer(Box::new(Type::U32));
        let schema = p.records.get_mut("Row").unwrap();
        for i in [0, width - 1] {
            schema[i].1 = owned.clone();
            fields[width - 1 - i].1 = Expr::Var("buf".into());
        }
        p.functions.push(Function {
            name: "pack".into(),
            params: vec![("buf".into(), owned)],
            result: Type::Named("Row".into()),
            body: Expr::Record("Row".into(), fields),
        });
        let error = local_collections::check_ownership(&p).unwrap_err();
        assert!(error.contains("used after move"), "{error}");
    }
}
