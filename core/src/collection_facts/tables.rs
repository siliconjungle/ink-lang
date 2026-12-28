//! Literal list storage for checked code. This only identifies existing
//! literals and their readers. It neither executes code nor infers values
//! for unknown inputs. Public and escaping lists still need fresh storage.
use crate::analysis::{children, walk};
use crate::core::{Expr, Program, Type};
use std::collections::{BTreeMap, BTreeSet};

/// Source function indexes, and the original unsigned comparison at each
/// branch. Selectors never call other selectors. No dynamic key is cached.
pub enum Table<'a> {
    Literal,
    Select(Selection<'a>),
}

pub enum Selection<'a> {
    Row(usize),
    If {
        operator: &'a str,
        threshold: u32,
        yes: Box<Selection<'a>>,
        no: Box<Selection<'a>>,
    },
}

/// Expression addresses identify the original checked let sites for the
/// lifetime of the borrowed program, never a serialized or reconstructed AST.
#[derive(Default)]
pub struct LiteralTables<'a> {
    definitions: BTreeMap<usize, Table<'a>>,
    reads: BTreeMap<usize, usize>,
}

// Limit optional work and the amount of storage retained by one module.
const MAX_VALUES: usize = 65_536;
const MAX_ROW: usize = 4096;
const MAX_SELECTOR_DEPTH: usize = 12;
const MAX_READ_SCOPE: usize = 256;

fn literal(e: &Expr, item: &Type) -> bool {
    let x = match e {
        Expr::Neg(x) if matches!(item, Type::F32 | Type::F64 | Type::I32) => x.as_ref(),
        x => x,
    };
    match (x, item) {
        (Expr::Num(_), Type::U32 | Type::U64 | Type::I32 | Type::F32 | Type::F64)
        | (Expr::Bool(_), Type::Bool) => true,
        (Expr::Float(bits), Type::F32) => f32::from_bits(*bits).is_finite(),
        (Expr::Double(bits), Type::F64) => f64::from_bits(*bits).is_finite(),
        _ => false,
    }
}

fn selection<'a>(
    expr: &'a Expr,
    argument: &str,
    rows: &BTreeMap<&str, usize>,
    depth: usize,
) -> Option<Selection<'a>> {
    let Expr::Call(name, args) = expr else {
        return None;
    };
    if args.is_empty() {
        return rows.get(name.as_str()).copied().map(Selection::Row);
    }
    if name != "choose" || depth >= MAX_SELECTOR_DEPTH {
        return None;
    }
    let [Expr::Binary(op, left, right), yes, no] = args.as_slice() else {
        return None;
    };
    let (Expr::Var(v), Expr::Num(n)) = (left.as_ref(), right.as_ref()) else {
        return None;
    };
    if v != argument || !matches!(op.as_str(), "<" | ">" | "<=" | ">=" | "==" | "!=") {
        return None;
    }
    Some(Selection::If {
        operator: op.as_str(),
        threshold: (*n).try_into().ok()?,
        yes: Box::new(selection(yes, argument, rows, depth + 1)?),
        no: Box::new(selection(no, argument, rows, depth + 1)?),
    })
}

// A slice is local to this lexical scope. It may never be returned, passed
// on, used by a closure, stored in another value, or used by a mutating path.
// The index and fallback must be inspected too, even for a literal index.
fn only_lookups(name: &str, body: &Expr) -> bool {
    let mut pending = vec![body];
    let mut used = false;
    for _ in 0..MAX_READ_SCOPE {
        let Some(e) = pending.pop() else { return used };
        match e {
            Expr::Var(v) | Expr::Let(v, ..) if v == name => return false,
            Expr::Lambda(..) => return false,
            Expr::Method(receiver, method, args)
                if method == "at_or" && matches!(receiver.as_ref(),Expr::Var(v) if v==name) =>
            {
                used = true;
                pending.extend(args);
            }
            Expr::Call(_, args) | Expr::Method(_, _, args) if args.len() > MAX_READ_SCOPE => {
                return false
            }
            Expr::Record(_, fields) if fields.len() > MAX_READ_SCOPE => return false,
            _ => pending.extend(children(e)),
        }
        if pending.len() > MAX_READ_SCOPE {
            return false;
        }
    }
    false
}

impl<'a> LiteralTables<'a> {
    pub fn analyse(p: &'a Program) -> Self {
        let mut remaining = MAX_VALUES;
        let mut rows = BTreeMap::new();
        for (index, f) in p.functions.iter().enumerate() {
            let ([], Type::List(item), Expr::Call(name, values)) =
                (f.params.as_slice(), &f.result, &f.body)
            else {
                continue;
            };
            if name == "list"
                && !values.is_empty()
                && values.len() <= remaining.min(MAX_ROW)
                && values.iter().all(|value| literal(value, item))
            {
                remaining -= values.len();
                rows.insert(f.name.as_str(), index);
            }
        }
        if rows.is_empty() {
            return Self::default();
        }
        let mut selectors = BTreeMap::new();
        for (index, f) in p.functions.iter().enumerate() {
            if let ([(argument, Type::U32)], Type::List(_)) = (f.params.as_slice(), &f.result) {
                if let Some(tree) = selection(&f.body, argument, &rows, 0) {
                    selectors.insert(f.name.as_str(), (index, tree));
                }
            }
        }
        let mut used = BTreeSet::new();
        let mut reads = BTreeMap::new();
        for f in &p.functions {
            walk(&f.body, |e| {
                let Expr::Let(name, _, init, body) = e else {
                    return;
                };
                let Expr::Call(callee, _) = init.as_ref() else {
                    return;
                };
                let Some(&index) = rows
                    .get(callee.as_str())
                    .or_else(|| selectors.get(callee.as_str()).map(|v| &v.0))
                else {
                    return;
                };
                if only_lookups(name, body) {
                    used.insert(index);
                    reads.insert(e as *const Expr as usize, index);
                }
            });
        }
        let mut definitions = BTreeMap::new();
        for (index, tree) in selectors.into_values() {
            if !used.contains(&index) {
                continue;
            }
            let mut pending = vec![&tree];
            while let Some(node) = pending.pop() {
                match node {
                    Selection::Row(i) => {
                        used.insert(*i);
                    }
                    Selection::If { yes, no, .. } => {
                        pending.push(yes);
                        pending.push(no);
                    }
                }
            }
            definitions.insert(index, Table::Select(tree));
        }
        for index in rows.into_values().filter(|index| used.contains(index)) {
            definitions.insert(index, Table::Literal);
        }
        Self { definitions, reads }
    }
    pub fn definitions(&self) -> &BTreeMap<usize, Table<'a>> {
        &self.definitions
    }
    pub fn read<'b>(&self, binding: &'b Expr) -> Option<(usize, Option<&'b Expr>)> {
        let index = *self.reads.get(&(binding as *const Expr as usize))?;
        let Expr::Let(_, _, init, _) = binding else {
            return None;
        };
        let Expr::Call(_, args) = init.as_ref() else {
            return None;
        };
        Some((index, args.first()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{check, syntax};

    const ROWS: &str = r#"module Tables;
        fn left()->List<u32>{return [1,2,3];}
        fn right()->List<u32>{return [7,8];}
        fn row(i:u32)->List<u32>{return choose(i<3,left(),right());}
    "#;

    #[test]
    fn index_only_sites_retain_exact_choices_and_original_arguments() {
        let p = syntax::parse(&format!(
            "{ROWS}
            fn read(i:u32)->u32{{
                let a=row(i+1);let b=left();
                return a.at_or(i,b.at_or(0,99));
            }}"
        ))
        .unwrap();
        check::check(&p).unwrap();
        let tables = LiteralTables::analyse(&p);
        assert_eq!(tables.definitions.len(), 3);
        let Table::Select(Selection::If {
            operator,
            threshold,
            yes,
            no,
        }) = &tables.definitions[&2]
        else {
            panic!()
        };
        assert_eq!((*operator, *threshold), ("<", 3));
        assert!(matches!(yes.as_ref(), Selection::Row(0)));
        assert!(matches!(no.as_ref(), Selection::Row(1)));
        let binding = &p.functions[3].body;
        assert!(matches!(
            tables.read(binding),
            Some((2, Some(Expr::Binary(..))))
        ));
        let Expr::Let(_, _, _, next) = binding else {
            panic!()
        };
        assert!(matches!(tables.read(next), Some((0, None))));
        assert!(tables.read(&binding.clone()).is_none());
    }

    #[test]
    fn no_private_storage_for_aliases_dynamic_rows_captures_or_shadowing() {
        for body in [
            "let a=row(i);return a;",
            "let a=row(i);return [a.at_or(0,0),length(a)];",
            "let a=row(i);return [a.at_or(0,length(a))];",
            "let a=row(i);let b=a;return [b.at_or(0,0)];",
            "let a=row(i);return left().map(fn(x)=>a.at_or(x,0));",
            "let a=row(i);let a=right();return a;",
            "let a=computed(i);return [a.at_or(0,0)];",
            "let a=indirect(i);return [a.at_or(0,0)];",
        ] {
            let p = syntax::parse(&format!(
                "{ROWS}
                fn computed(i:u32)->List<u32>{{return [i,1];}}
                fn indirect(i:u32)->List<u32>{{return choose(i<7,left(),computed(i));}}
                fn read(i:u32)->List<u32>{{{body}}}"
            ))
            .unwrap();
            let t = LiteralTables::analyse(&p);
            assert!(t.definitions.is_empty() && t.reads.is_empty(), "{body}");
        }
    }

    #[test]
    fn oversized_scans_and_plain_nonfinite_literals_decline() {
        let mut e = Expr::Method(
            Box::new(Expr::Var("v".into())),
            "at_or".into(),
            vec![Expr::Num(0), Expr::Num(0)],
        );
        for _ in 0..MAX_READ_SCOPE {
            e = Expr::Neg(Box::new(e));
        }
        assert!(!only_lookups("v", &e));
        assert!(!literal(&Expr::Float(0x7fc01234), &Type::F32));
        assert!(!literal(&Expr::Double(f64::INFINITY.to_bits()), &Type::F64));
    }
}
