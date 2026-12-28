//! Identify the original operations of a linear list reduction without
//! substituting terms. No new bindings or expression identities are created.
use crate::core::{Expr, Type};

/// A sequence of method nodes in evaluation order. Each named result has
/// exactly one use as the next receiver or the argument to the terminal sum.
pub struct WordSum<'a> {
    pub source: &'a Expr,
    pub stages: Vec<(&'a str, &'a Expr, &'a Expr)>, // method, lambda, original site
}

// Keep the entire optional scan bounded, including expressions with long let
// spines. On exhaustion the backends emit the ordinary bindings.
const MAX_STAGES: usize = 8;
const MAX_TERMS: usize = 64;

/// Query only checked syntax, with the scalar result type and the lexical
/// environment at the first let. These are scheduling facts for literal
/// emission. They do not authorize algebraic rewrites or work elimination.
///
/// A callback can only observe one element and immutable words. All of its
/// operations are total. In particular, no later callback can observe an
/// intermediate list, call a helper, move a value, or fail before an earlier
/// stage. Retain each operation and each predicate in source order per item.
pub fn word_sum<'a, 't>(
    mut tail: &'a Expr,
    word: &Type,
    lookup: impl Fn(&str) -> Option<&'t Type>,
) -> Option<WordSum<'a>> {
    if !matches!(word, Type::U32 | Type::I32) || !matches!(tail, Expr::Let(..)) {
        return None;
    }
    let mut source = None;
    let mut previous = None;
    let mut names = Vec::new();
    let mut stages = Vec::new();
    let mut budget = MAX_TERMS;
    let is_list = |ty: &Type| matches!(ty,Type::List(t) if t.as_ref()==word);
    loop {
        let (binding, mut value) = match tail {
            Expr::Let(name, annotation, value, body) => {
                if !matches!(value.as_ref(), Expr::Method(..))
                    || annotation.as_deref().is_some_and(|t| !is_list(t))
                    || lookup(name).is_some()
                    || names.contains(&name)
                {
                    return None;
                }
                tail = body;
                (Some(name), value.as_ref())
            }
            Expr::Call(n, args) if n == "sum" && args.len() == 1 => (None, &args[0]),
            _ => return None,
        };
        // A single binding can already contain several directly chained stages.
        let start = stages.len();
        while let Expr::Method(receiver, method, args) = value {
            if stages.len() == MAX_STAGES {
                return None;
            }
            let [lambda @ Expr::Lambda(param, expr)] = args.as_slice() else {
                return None;
            };
            if lookup(param).is_some() || names.contains(&param) {
                return None;
            }
            let scalar = |name: &str| name == param || lookup(name) == Some(word);
            let mut reads_element = false;
            let mut pending = match (method.as_str(), expr.as_ref()) {
                ("filter", Expr::Binary(op, l, r))
                    if matches!(op.as_str(), "<" | "<=" | ">" | ">=" | "==" | "!=") =>
                {
                    vec![l.as_ref(), r.as_ref()]
                }
                ("map", body) => vec![body],
                _ => return None,
            };
            while let Some(node) = pending.pop() {
                budget = budget.checked_sub(1)?;
                match node {
                    Expr::Num(_) => {}
                    Expr::Var(v) if scalar(v) => reads_element |= v == param,
                    Expr::Binary(op, l, r) if matches!(op.as_str(), "+" | "-" | "*") => {
                        pending.push(r);
                        pending.push(l);
                    }
                    _ => return None,
                }
            }
            // An unconstrained literal map can default to a different width.
            if !reads_element {
                return None;
            }
            stages.push((method.as_str(), lambda, value));
            value = receiver;
        }
        stages[start..].reverse();
        let Expr::Var(input) = value else { return None };
        match previous {
            None if lookup(input).is_some_and(is_list) => source = Some(value),
            Some(name) if name == input => {}
            _ => return None,
        }
        let Some(name) = binding else {
            return Some(WordSum {
                source: source?,
                stages,
            });
        };
        names.push(name);
        previous = Some(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn methods(body: &str) -> Option<Vec<String>> {
        let text = format!("module tests; fn compute(xs:List<u32>,k:u32)->u32{{{body}}}");
        let p = crate::syntax::parse(&text).unwrap();
        let f = &p.functions[0];
        let env: crate::check::Env = f.params.iter().cloned().collect();
        let plan = word_sum(&f.body, &f.result, |name| env.get(name))?;
        crate::check::check(&p).unwrap();
        assert!(matches!(plan.source,Expr::Var(n) if n=="xs"));
        Some(plan.stages.iter().map(|(m, _, _)| m.to_string()).collect())
    }
    #[test]
    fn retain_receiver_and_stage_order_across_lets() {
        let cases=[
            ("let a=xs.map(fn(v)=>v+k);let b=a.map(fn(v)=>v*3);return sum(b);",vec!["map","map"]),
            ("let a:List<u32>=xs.filter(fn(v)=>v<k).map(fn(v)=>v+k);return sum(a.filter(fn(v)=>v>1));",vec!["filter","map","filter"]),
        ];
        for (body, want) in cases {
            assert_eq!(methods(body).unwrap(), want);
        }
    }
    #[test]
    fn reject_observable_or_unsupported_chains() {
        for body in [
            "let a=xs.map(fn(v)=>v+k);return sum(a)+length(a);",
            "let a=xs.map(fn(v)=>v+k);return sum(a.map(fn(v)=>v+length(a)));",
            "let a=xs.map(fn(v)=>v+k);let b=xs.map(fn(v)=>v*3);return sum(b);",
            "let a=xs.map(fn(v)=>v+k);let a=a.map(fn(v)=>v+k);return sum(a);",
            "let xs=xs.map(fn(v)=>v+k);return sum(xs);",
            "let a=xs.map(fn(k)=>k+1);return sum(a);",
            "let a=xs.filter(fn(v)=>v<k);return sum(a.map(fn(v)=>helper(v)));",
            "let a=xs.map(fn(v)=>v+k);return sum(a.map(fn(v)=>1));",
            "let a=xs.map(fn(v)=>v+k);return length(a);",
            "let a=xs.map(fn(v)=>v+k);let b=opaque(a);return sum(b);",
        ] {
            assert!(methods(body).is_none(), "{body}");
        }
    }
    #[test]
    fn analysis_is_bounded() {
        let mut src = "let a0=xs.map(fn(x)=>x+k);".to_string();
        for i in 1..MAX_STAGES {
            src += &format!("let a{i}=a{}.map(fn(x)=>x+k);", i - 1);
        }
        assert_eq!(
            methods(&format!("{src}return sum(a{});", MAX_STAGES - 1))
                .unwrap()
                .len(),
            MAX_STAGES
        );
        assert!(methods(&format!(
            "{src}return sum(a{}.map(fn(x)=>x+k));",
            MAX_STAGES - 1
        ))
        .is_none());
    }
}
