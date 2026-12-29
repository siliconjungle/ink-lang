use crate::{
    primitives::{CheckedCall, CheckedInput},
    syntax::*,
    LangResult,
};
use std::collections::{BTreeMap, BTreeSet};
pub type Env = BTreeMap<String, Type>;

pub fn is_word(t: &Type) -> bool {
    matches!(t, Type::U32 | Type::U64 | Type::I32)
}

pub fn is_number(t: &Type) -> bool {
    is_word(t) || matches!(t, Type::F32 | Type::F64)
}

/// Executable numerical values; logical correspondence has its own admission.
pub fn is_numeric_value(t: &Type) -> bool {
    is_number(t) || *t == Type::Int
}

// Unsuffixed literals keep the historical u64 default, but use an expected
// word type from a signature, operator or collection lambda. No implicit
// conversion of typed values is permitted.
pub fn infer(e: &Expr, env: &Env, p: &Program) -> LangResult<Type> {
    infer_context(e, env, p, None)
}
pub fn infer_as(e: &Expr, env: &Env, p: &Program, want: &Type) -> LangResult<Type> {
    infer_as_with(e, env, p, want, None)
}

fn infer_as_with(
    e: &Expr,
    env: &Env,
    p: &Program,
    want: &Type,
    previous: CheckedInput<'_>,
) -> LangResult<Type> {
    let got = infer_with(e, env, p, Some(want), previous)?;
    if &got != want {
        let error = format!("expected {want:?}, got {got:?}");
        let mut value = e;
        while let Expr::Let(_, _, _, tail) = value {
            value = tail;
        }
        crate::diagnostics::note(value, &error);
        return Err(error);
    }
    Ok(got)
}
/// Contextual numeric type hint shared by independent backends.
pub fn hint(e: &Expr, env: &Env, p: &Program) -> Option<Type> {
    match e {
        Expr::Num(_) => None,
        Expr::Binary(op, a, b) if ["+", "-", "*"].contains(&op.as_str()) => {
            hint(a, env, p).or_else(|| hint(b, env, p))
        }
        // Every other admitted binary operator produces Bool. It cannot
        // supply a numeric hint. Re-inferring it here duplicates the full
        // subtree walk at each enclosing Boolean operator; normal inference
        // below still validates its operands and rejects invalid operators.
        Expr::Binary(..) => None,
        _ => infer(e, env, p).ok().filter(is_numeric_value),
    }
}
/// Source typing with an explicit expected context, shared by backends.
#[inline(always)]
pub fn infer_context(e: &Expr, env: &Env, p: &Program, want: Option<&Type>) -> LangResult<Type> {
    infer_with(e, env, p, want, None)
}
#[inline(always)]
fn infer_with(
    e: &Expr,
    env: &Env,
    p: &Program,
    want: Option<&Type>,
    previous: CheckedInput<'_>,
) -> LangResult<Type> {
    infer_inner(e, env, p, want, previous).inspect_err(|error| crate::diagnostics::note(e, error))
}
fn infer_inner(
    e: &Expr,
    env: &Env,
    p: &Program,
    want: Option<&Type>,
    previous: CheckedInput<'_>,
) -> LangResult<Type> {
    if let Some(result) = CheckedCall::lookup(previous, e) {
        return result;
    }
    if let Some(result) = crate::local_collections::infer(e, env, p, want) {
        return result;
    }
    match e {
        Expr::Call(n, _)
            if crate::word::primitive(n)
                || [
                    "Some",
                    "Ok",
                    "Err",
                    "Int",
                    "checked_add",
                    "checked_sub",
                    "checked_mul",
                    "list",
                ]
                .contains(&n.as_str()) =>
        {
            infer_value_constructor(e, env, p, want)
        }
        Expr::Unit | Expr::String(_) => infer_value_constructor(e, env, p, want),
        Expr::Var(n) if n == "None" => infer_value_constructor(e, env, p, want),
        Expr::Field(x, _) if matches!(x.as_ref(), Expr::Var(n) if p.enums.contains_key(n) && !env.contains_key(n)) => {
            infer_value_constructor(e, env, p, want)
        }
        Expr::Float(_) => Ok(Type::F32),
        Expr::Double(_) => Ok(Type::F64),
        Expr::Neg(e) => {
            let ty = want
                .filter(|t| is_numeric_value(t))
                .cloned()
                .or_else(|| hint(e, env, p))
                .unwrap_or(Type::I32);
            if let (Type::I32, Expr::Num(n)) = (&ty, e.as_ref()) {
                if *n <= 2147483648 {
                    return Ok(Type::I32);
                }
            }
            infer_as_with(e, env, p, &ty, previous)?;
            if !is_numeric_value(&ty) {
                return Err("negation requires numeric value".into());
            }
            Ok(ty)
        }
        Expr::Let(..) => {
            // A body is typed in its binding's scope and nothing returns to
            // an outer one, so a chain of lets extends one copy of the
            // environment in place instead of copying it at every binding.
            let mut local = env.clone();
            let mut rest = e;
            loop {
                let Expr::Let(n, t, a, b) = rest else {
                    return infer_context(rest, &local, p, want);
                };
                let ty = infer_context(a, &local, p, t.as_deref())?;
                if t.as_deref().is_some_and(|t| t != &ty) {
                    crate::diagnostics::note(a, "let binding type mismatch");
                    return Err("let binding type mismatch".into());
                }
                local.insert(n.clone(), ty);
                rest = b;
                if matches!(rest, Expr::Let(..)) {
                    // What `infer_context` asks first of any expression.
                    if let Some(result) = crate::local_collections::infer(rest, &local, p, want) {
                        return result;
                    }
                }
            }
        }
        Expr::Record(n, fields) => {
            let schema = p.records.get(n).ok_or("unknown record")?;
            if fields.len() != schema.len() {
                return Err("record field count mismatch".into());
            }
            let mut names = BTreeSet::new();
            for (name, e) in fields {
                if !names.insert(name) {
                    return Err("duplicate record field".into());
                }
                let ty = schema
                    .iter()
                    .find(|(f, _)| f == name)
                    .ok_or("unknown record field")?;
                infer_as(e, env, p, &ty.1)?;
            }
            Ok(Type::Named(n.clone()))
        }
        Expr::Field(e, n) => match infer(e, env, p)? {
            Type::Named(record) => p
                .records
                .get(&record)
                .and_then(|fs| fs.iter().find(|(f, _)| f == n))
                .map(|(_, t)| t.clone())
                .ok_or("unknown record field".into()),
            Type::Vector(t, k) => {
                let index = ["x", "y", "z", "w"]
                    .iter()
                    .position(|f| *f == n)
                    .ok_or("unknown vector component")?;
                if index >= k as usize {
                    return Err("vector component outside dimension".into());
                }
                Ok(*t)
            }
            _ => Err("field access requires record/vector".into()),
        },
        Expr::Num(n) => {
            if want == Some(&Type::Int) {
                return Ok(Type::Int);
            }
            if want == Some(&Type::I32) {
                if *n > i32::MAX as u64 {
                    return Err("literal outside i32 range".into());
                }
                return Ok(Type::I32);
            }
            if want == Some(&Type::F32) {
                let f = *n as f32;
                if f as u128 != *n as u128 {
                    return Err("integer literal is not exact in f32; use a decimal literal".into());
                }
                return Ok(Type::F32);
            }
            if want == Some(&Type::F64) {
                if (*n as f64) as u128 != *n as u128 { return Err("integer literal is not exact in f64; use a decimal literal or explicit conversion".into()); }
                return Ok(Type::F64);
            }
            if want == Some(&Type::U32) {
                if *n > u32::MAX as u64 {
                    return Err("literal is outside u32 range".into());
                }
                Ok(Type::U32)
            } else {
                Ok(Type::U64)
            }
        }
        Expr::Bool(_) => Ok(Type::Bool),
        Expr::Var(n) => env
            .get(n)
            .cloned()
            .ok_or_else(|| format!("unbound name {n}")),
        Expr::Binary(..) => infer_binary(e, env, p, want, previous),
        Expr::Call(..) => infer_call(e, env, p, want),
        Expr::Method(..) => infer_method(e, env, p, want),
        Expr::Lambda(..) => {
            Err("lambda is only permitted as a collection operator argument".into())
        }
        _ => Err(
            "stateful expression is not supported inside an expression-only pure function".into(),
        ),
    }
}

pub fn params_env(params: &[(String, Type)]) -> LangResult<Env> {
    let mut env = Env::new();
    for (n, t) in params {
        if env.insert(n.clone(), t.clone()).is_some() {
            return Err(format!("duplicate parameter {n}"));
        }
    }
    Ok(env)
}

pub(crate) fn calls(e: &Expr, out: &mut BTreeSet<String>) {
    match e {
        Expr::Call(n, args) => {
            if !crate::word::primitive(n) && !crate::primitives::primitive(n)
                && ![
                    "sum",
                    "list",
                    "Int",
                    "Some",
                    "Ok",
                    "Err",
                    "checked_add",
                    "checked_sub",
                    "checked_mul",
                    "count",
                    "foldr",
                    "fold_until",
                    "foldl",
                    "choose",
                    "repeat",
                    "repeat_until",
                    "buffer",
                    "buffer_fill",
                    "parallel_map",
                    "length",
                    "vec2",
                    "vec3",
                    "vec4",
                    "quot_or",
                    "rem_or",
                ]
                .contains(&n.as_str())
            {
                out.insert(n.clone());
            }
            for a in args {
                calls(a, out);
            }
        }
        Expr::Binary(_, a, b) => {
            calls(a, out);
            calls(b, out);
        }
        Expr::Method(e, _, args) => {
            calls(e, out);
            for a in args {
                calls(a, out);
            }
        }
        Expr::Lambda(_, e) | Expr::Neg(e) | Expr::Field(e, _) | Expr::Try(e) => calls(e, out),
        Expr::Let(_, _, a, b) => {
            calls(a, out);
            calls(b, out);
        }
        Expr::Record(_, fields) => {
            for (_, e) in fields {
                calls(e, out);
            }
        }
        _ => {}
    }
}

pub fn check(p: &Program) -> LangResult<()> {
    check_impl(p, false, None).map(|_| ())
}
/// Unsealed authoring inputs still receive typing, ownership and dependency
/// checks. Only the authored-descent certificates are left as exported goals.
pub fn check_termination_source(p:&Program)->LangResult<()> {
    check_impl(p, true, None).map(|_| ())
}
/// The pure checker consults the linked signatures, nominal types, and the
/// current body. Keep the dependency test in sync with infer_context and its
/// collection helpers. No syntax, hashes or serialized cache entries are
/// accepted as witnesses. All global judgments are checked again.
struct Prior<'a> {
    program: &'a Program,
    changed_records: BTreeSet<String>,
}
impl<'a> Prior<'a> {
    fn new(p: &Program, previous: &'a crate::core::CheckedModule) -> Option<Self> {
        let old = previous.program();
        if p.module != old.module
            || p.ids != old.ids
            || p.enums != old.enums
            || p.functions.len() != old.functions.len()
            || !p.functions.iter().zip(&old.functions).all(|(x, y)| {
                x.name == y.name && x.params == y.params && x.result == y.result
            })
        {
            return None;
        }
        let mut changed_records = BTreeSet::new();
        for (name, fields) in &old.records {
            if p.records.get(name) != Some(fields) {
                changed_records.insert(name.clone());
            }
        }
        changed_records.extend(p.records.keys().filter(|n| !old.records.contains_key(*n)).cloned());
        if !changed_records.is_empty() {
            // A signature or a field of an otherwise unchanged record could
            // expose the changed type without a local constructor. Conservatively
            // fall back for the whole program if such an edge exists. This also
            // covers transitive type paths by their first changed endpoint.
            let mut exposed = BTreeSet::new();
            for f in &p.functions {
                for (_, ty) in &f.params {
                    crate::analysis::type_children(ty, &mut exposed);
                }
                crate::analysis::type_children(&f.result, &mut exposed);
            }
            for (name, fields) in &p.records {
                if !changed_records.contains(name) {
                    for (_, ty) in fields {
                        crate::analysis::type_children(ty, &mut exposed);
                    }
                }
            }
            if !exposed.is_disjoint(&changed_records) {
                return None;
            }
        }
        Some(Self { program: old, changed_records })
    }
    fn reusable(&self, index: usize, body: &Expr) -> bool {
        if self.program.functions[index].body != *body {
            return false;
        }
        if self.changed_records.is_empty() {
            return true;
        }
        // These are the only body nodes that can introduce a nominal record
        // type independently of the checked signature/field environment.
        let mut used = BTreeSet::new();
        crate::analysis::walk(body, |e| match e {
            Expr::Record(name, _) => { used.insert(name.clone()); }
            Expr::Let(_, Some(t), _, _) => crate::analysis::type_children(t, &mut used),
            Expr::Call(..) | Expr::Method(..) | Expr::Var(_) | Expr::Binary(..)
            | Expr::Num(_) | Expr::Bool(_) | Expr::Float(_) | Expr::Double(_)
            | Expr::Neg(_) | Expr::Let(_, None, ..) | Expr::String(_) | Expr::Unit
            | Expr::Try(_) | Expr::Field(..) | Expr::Lambda(..) => {}
        });
        used.is_disjoint(&self.changed_records)
    }
}
pub(crate) fn check_edit(p: &Program, previous: &crate::core::CheckedModule) -> LangResult<usize> {
    check_impl(p, false, Prior::new(p, previous))
}
// The reference and the checker share this set. Parser keywords and method
// names have different rules and must not reserve additional function names.
const SPECIAL_FUNCTIONS: &[&str] = &[
    "sum",
    "list",
    "Int",
    "Some",
    "Ok",
    "Err",
    "checked_add",
    "checked_sub",
    "checked_mul",
    "count",
    "foldr",
    "fold_until",
    "foldl",
    "choose",
    "repeat",
    "repeat_until",
    "buffer",
    "buffer_fill",
    "parallel_map",
    "length",
    "vec2",
    "vec3",
    "vec4",
    "quot_or",
    "rem_or",
];

/// Built-in names that cannot be used for a top-level pure function.
pub fn reserved_function_names() -> impl Iterator<Item = &'static str> {
    crate::word::NAMES
        .iter()
        .chain(crate::primitives::NAMES)
        .chain(SPECIAL_FUNCTIONS)
        .copied()
}

fn check_impl(p: &Program, authoring: bool, prior: Option<Prior<'_>>) -> LangResult<usize> {
    crate::declarations::indexed(p, || check_program(p, authoring, prior))
}

fn check_program(p: &Program, authoring: bool, prior: Option<Prior<'_>>) -> LangResult<usize> {
    let mut names = BTreeSet::new();
    let mut reused = 0;
    for (index, f) in p.functions.iter().enumerate() {
        for (_, t) in &f.params {
            crate::statecheck::validate_type(t, p)?;
        }
        crate::statecheck::validate_type(&f.result, p)?;
        if crate::word::primitive(&f.name)
            || crate::primitives::primitive(&f.name)
            || SPECIAL_FUNCTIONS.contains(&f.name.as_str())
        {
            return Err(format!(
                "reserved function name '{}'. Rename this function to avoid the built-in",
                f.name
            ));
        }
        if !names.insert(f.name.clone()) {
            return Err(format!("duplicate function {}", f.name));
        }
        if prior.as_ref().is_some_and(|old| old.reusable(index, &f.body)) {
            reused += 1;
            continue;
        }
        let got = infer_as(&f.body, &params_env(&f.params)?, p, &f.result)?;
        if got != f.result {
            return Err(format!(
                "{}: declared {:?}, returns {got:?}",
                f.name, f.result
            ));
        }
    }
    if authoring { crate::termination::obligations(p)?; }
    else { crate::termination::check(p)?; }
    let mut groups = BTreeMap::new();
    for (group_id, indices) in crate::analysis::recursive_function_groups(p)?.iter().enumerate() {
        if indices.len() > 1 {
            let functions = indices.iter().map(|&i| &p.functions[i]).collect::<Vec<_>>();
            crate::structural_descent::check_group(&functions, p)?;
            for f in functions { groups.insert(f.name.clone(), group_id); }
        }
    }
    fn visit(
        n: &str,
        p: &Program,
        groups: &BTreeMap<String, usize>,
        by_name: &BTreeMap<&str, &Function>,
        stack: &mut BTreeSet<String>,
        done: &mut BTreeSet<String>,
    ) -> LangResult<()> {
        if done.contains(n) {
            return Ok(());
        }
        if stack.len() >= crate::nesting::limit(128) {
            return Err("function dependency nesting limit exceeded".into());
        }
        if !stack.insert(n.into()) {
            return Err(format!(
                "recursive call to {n}: no decreasing measure has been proved"
            ));
        }
        let f = by_name.get(n).ok_or_else(|| format!("unknown function {n}"))?;
        let mut deps = BTreeSet::new();
        calls(&f.body, &mut deps);
        if deps.remove(n) && !p.termination.measures.contains_key(n) {
            crate::recursion::check_function(f, p)?;
        }
        for d in deps {
            if groups.get(n).is_some() && groups.get(n) == groups.get(&d) { continue; }
            visit(&d, p, groups, by_name, stack, done)?;
        }
        stack.remove(n);
        done.insert(n.into());
        Ok(())
    }
    // Duplicate names have already been rejected. Index the original declarations
    // once without changing traversal order, cycle handling or nesting checks.
    let by_name = p.functions.iter().map(|f| (f.name.as_str(), f)).collect();
    let mut done = BTreeSet::new();
    for f in &p.functions {
        visit(&f.name, p, &groups, &by_name, &mut BTreeSet::new(), &mut done)?;
    }
    crate::statecheck::check(p)?;
    crate::local_collections::check_ownership(p)?;
    Ok(reused)
}

// Keep constructor/word temporaries out of ordinary recursive typing frames.
#[inline(never)]
fn infer_value_constructor(
    e: &Expr,
    env: &Env,
    p: &Program,
    want: Option<&Type>,
) -> LangResult<Type> {
    match e {
        Expr::Call(n, args) if crate::word::primitive(n) => {
            if args.len() != if crate::word::unary(n) { 1 } else { 2 } {
                return Err("word operation arity".into());
            }
            if let Some((input,output))=crate::word::conversion(n) {
                infer_as(&args[0],env,p,&input)?;
                return Ok(output);
            }
            let context = want
                .filter(|t| is_word(t))
                .cloned()
                .or_else(|| hint(&args[0], env, p));
            let t = infer_context(&args[0], env, p, context.as_ref())?;
            if !is_word(&t) {
                return Err("word operation requires fixed integers".into());
            }
            for (a, t) in args.iter().zip(crate::word::arguments(n, &t)) {
                infer_as(a, env, p, &t)?;
            }
            Ok(t)
        }
        Expr::Unit => Ok(Type::Unit),
        Expr::String(_) => Ok(Type::String),
        Expr::Var(n) if n == "None" => match want {
            Some(Type::Option(_)) => Ok(want.unwrap().clone()),
            _ => Err("None needs an expected Option<T> type".into()),
        },
        Expr::Field(x, variant) if matches!(x.as_ref(), Expr::Var(n) if p.enums.contains_key(n) && !env.contains_key(n)) =>
        {
            let Expr::Var(n) = x.as_ref() else {
                unreachable!()
            };
            if !p.enums[n].contains(variant) {
                return Err("unknown enum variant".into());
            }
            Ok(Type::Named(n.clone()))
        }
        Expr::Call(n, args) if ["Some", "Ok", "Err"].contains(&n.as_str()) => {
            if args.len() != 1 {
                return Err(format!("{n} expects one argument"));
            }
            let inner = match (n.as_str(), want) {
                ("Some", Some(Type::Option(t)))
                | ("Ok", Some(Type::Result(t, _)))
                | ("Err", Some(Type::Result(_, t))) => t.as_ref(),
                _ => return Err(format!("{n} needs an expected Option/Result type")),
            };
            infer_as(&args[0], env, p, inner)?;
            Ok(want.unwrap().clone())
        }
        Expr::Call(n, args) if n == "Int" => {
            if args.len() != 1
                || !matches!(
                    infer(&args[0], env, p)?,
                    Type::U32 | Type::U64 | Type::I32 | Type::Int
                )
            {
                return Err("Int expects one integer argument".into());
            }
            Ok(Type::Int)
        }
        Expr::Call(n, args)
            if ["checked_add", "checked_sub", "checked_mul"].contains(&n.as_str()) =>
        {
            if args.len() != 2 {
                return Err("checked arithmetic expects two arguments".into());
            }
            let context = match want {
                Some(Type::Result(t, _)) if is_word(t) => Some(t.as_ref()),
                _ => None,
            };
            let hint = context
                .cloned()
                .or_else(|| hint(&args[0], env, p))
                .or_else(|| hint(&args[1], env, p));
            let ty = infer_context(&args[0], env, p, hint.as_ref())?;
            if !is_word(&ty) {
                return Err("checked arithmetic requires fixed integers".into());
            }
            infer_as(&args[1], env, p, &ty)?;
            Ok(Type::Result(
                Box::new(ty),
                Box::new(Type::Named("ArithmeticError".into())),
            ))
        }
        Expr::Call(n, args) if n == "list" => {
            let context = match want {
                Some(Type::List(t)) => Some(&**t),
                _ => None,
            };
            let ty = if let Some(t) = context {
                t.clone()
            } else if let Some(first) = args.first() {
                infer(first, env, p)?
            } else {
                return Err("empty list needs an expected List<T> type".into());
            };
            if crate::local_collections::owned(&ty, p) {
                return Err("immutable lists cannot own temporary storage".into());
            }
            for item in args {
                infer_as(item, env, p, &ty)?;
            }
            Ok(Type::List(Box::new(ty)))
        }
        _ => unreachable!("value constructor dispatch"),
    }
}

// Keep recursive typing frames proportional to the active expression form.

#[inline(never)]
fn infer_binary(
    e: &Expr,
    env: &Env,
    p: &Program,
    want: Option<&Type>,
    previous: CheckedInput<'_>,
) -> LangResult<Type> {
    match e {
        Expr::Binary(op, a, b) => {
            let numeric = if ["+", "-", "*"].contains(&op.as_str()) {
                want.filter(|t| is_numeric_value(t)).cloned()
            } else {
                None
            }
            .or_else(|| {
                // A hint can only affect how the left operand is checked.
                // A fixed signature, field or typed leaf needs no contextual
                // number. Validate it once, including every call argument.
                let fixed = match a.as_ref() {
                    Expr::Float(_)
                    | Expr::Double(_)
                    | Expr::Bool(_)
                    | Expr::Field(..)
                    | Expr::Unit
                    | Expr::String(_)
                    | Expr::Record(..) => true,
                    Expr::Var(name) => name != "None",
                    Expr::Call(name, _) => {
                        !crate::word::primitive(name) && !SPECIAL_FUNCTIONS.contains(&name.as_str())
                    }
                    _ => false,
                };
                if fixed && !crate::diagnostics::recording() {
                    None
                } else {
                    hint(a, env, p).or_else(|| hint(b, env, p))
                }
            });
            let at = infer_with(a, env, p, numeric.as_ref(), previous)?;
            let bt = infer_with(b, env, p, Some(&at), previous)?;
            if at != bt {
                return Err(format!(
                    "operator {op}: different operand types {at:?}, {bt:?}"
                ));
            }
            match op.as_str() {
                "+" | "-" | "*" if is_numeric_value(&at) => Ok(at),
                "<" | ">" | "<=" | ">=" if is_numeric_value(&at) => Ok(Type::Bool),
                "==" | "!=" if !crate::local_collections::owned(&at, p) => Ok(Type::Bool),
                "&&" | "||" if at == Type::Bool => Ok(Type::Bool),
                _ => Err(format!("operator {op} does not accept {at:?}")),
            }
        }
        _ => unreachable!("binary typing dispatch"),
    }
}

#[inline(never)]
fn infer_call(e: &Expr, env: &Env, p: &Program, want: Option<&Type>) -> LangResult<Type> {
    match e {
        Expr::Call(n, args) if crate::primitives::primitive(n) => {
            let mut checked = None;
            let first = crate::primitives::input_type(n, args.first(), |x| {
                let result = infer(x, env, p);
                checked = CheckedCall::capture(x, &result);
                result
            })?;
            let (params, result) = crate::primitives::signature(n, first.as_ref())?;
            if args.len() != params.len() {
                return Err(format!("{n}: argument count mismatch"));
            }
            for (arg, ty) in args.iter().zip(params) {
                infer_as_with(arg, env, p, &ty, checked.as_ref())?;
            }
            Ok(result)
        }
        Expr::Call(n, args) if ["vec2", "vec3", "vec4"].contains(&n.as_str()) => {
            let k = n.as_bytes()[3] - b'0';
            if args.len() != k as usize {
                return Err("vector arity mismatch".into());
            }
            let context = match want {
                Some(Type::Vector(t, m)) if *m == k => Some(&**t),
                _ => None,
            };
            let ty = infer_context(&args[0], env, p, context)?;
            if !matches!(ty, Type::U32 | Type::I32 | Type::F32) {
                return Err("vector components require 32-bit numeric values".into());
            }
            for e in &args[1..] {
                infer_as(e, env, p, &ty)?;
            }
            Ok(Type::Vector(Box::new(ty), k))
        }
        Expr::Call(n, args) if n == "repeat" => {
            if args.len() != 3 {
                return Err(
                    "repeat expects bound, initial value and nested index/accumulator lambda"
                        .into(),
                );
            }
            let Expr::Num(bound) = args[0] else {
                return Err("repeat requires literal bound".into());
            };
            if bound > 65536 {
                return Err("repeat bound exceeds 65536".into());
            }
            let ty = infer_context(&args[1], env, p, want)?;
            let Expr::Lambda(index, inner) = &args[2] else {
                return Err("repeat index lambda".into());
            };
            let Expr::Lambda(acc, body) = inner.as_ref() else {
                return Err("repeat accumulator lambda".into());
            };
            let mut local = env.clone();
            local.insert(index.clone(), Type::U32);
            local.insert(acc.clone(), ty.clone());
            infer_as(body, &local, p, &ty)?;
            Ok(ty)
        }
        Expr::Call(n, args) if n == "quot_or" || n == "rem_or" => {
            if args.len() != 3 {
                return Err("division expects two operands and zero/overflow fallback".into());
            }
            let ty = infer_context(&args[0], env, p, want)?;
            if !is_word(&ty) {
                return Err("integer division requires word values".into());
            }
            for e in &args[1..] {
                infer_as(e, env, p, &ty)?;
            }
            Ok(ty)
        }
        Expr::Call(n, args) if n == "choose" => {
            if args.len() != 3 {
                return Err("choose expects three arguments".into());
            }
            infer_as(&args[0], env, p, &Type::Bool)?;
            // An empty first arm contributes no element type. Without an
            // enclosing type, check the other arm first, just as a trailing
            // empty list would use the type of the leading arm. Only the
            // checking order changes. Evaluation still uses the original arms.
            if want.is_none()
                && matches!(&args[1], Expr::Call(n, items) if n == "list" && items.is_empty())
            {
                let ty = infer(&args[2], env, p)?;
                return infer_as(&args[1], env, p, &ty);
            }
            let context = want
                .cloned()
                .or_else(|| hint(&args[1], env, p))
                .or_else(|| hint(&args[2], env, p));
            let ty = infer_context(&args[1], env, p, context.as_ref())?;

            infer_as(&args[2], env, p, &ty)?;
            Ok(ty)
        }
        Expr::Call(n, args) if n == "sum" || n == "count" => {
            if args.len() != 1 {
                return Err(format!("{n} expects one argument"));
            }
            let list_want = if n == "sum" {
                want.filter(|t| is_numeric_value(t))
                    .map(|t| Type::List(Box::new(t.clone())))
            } else {
                None
            };
            let ty = infer_context(&args[0], env, p, list_want.as_ref())?;
            if n == "count" && matches!(ty, Type::List(_)) {
                return Ok(if want == Some(&Type::U64) {
                    Type::U64
                } else {
                    Type::Int
                });
            }
            match ty {
                Type::List(t) if is_numeric_value(&t) => {
                    Ok(if n == "count" { Type::U64 } else { *t })
                }
                _ => Err(format!("{n} requires List<u32> or List<u64>")),
            }
        }
        Expr::Call(n, args) if n == "fold_until" => {
            if args.len() != 4 {
                return Err("fold_until expects list, initial, stop and step callbacks".into());
            }
            let Type::List(item_type) = infer(&args[0], env, p)? else {
                return Err("fold_until needs a list".into());
            };
            let result = infer_context(&args[1], env, p, want)?;
            crate::statecheck::validate_type(&result, p)?;
            for (callback, output) in [(&args[2], Type::Bool), (&args[3], result.clone())] {
                let Expr::Lambda(item, rest) = callback else {
                    return Err("fold_until needs nested lambdas".into());
                };
                let Expr::Lambda(acc, body) = rest.as_ref() else {
                    return Err("fold_until needs nested lambdas".into());
                };
                let mut local = env.clone();
                local.insert(item.clone(), (*item_type).clone());
                local.insert(acc.clone(), result.clone());
                infer_as(body, &local, p, &output)?;
            }
            Ok(result)
        }
        Expr::Call(n, args) if n == "foldr" || n == "foldl" => {
            if args.len() != 3 {
                return Err("foldr expects list, initial and step callback".into());
            }
            let Type::List(item_type) = infer(&args[0], env, p)? else {
                return Err("foldr needs a list".into());
            };
            let result = infer_context(&args[1], env, p, want)?;
            crate::statecheck::validate_type(&result, p)?;
            let Expr::Lambda(item, rest) = &args[2] else {
                return Err("foldr needs nested lambdas".into());
            };
            let Expr::Lambda(acc, body) = rest.as_ref() else {
                return Err("foldr needs nested lambdas".into());
            };
            let mut local = env.clone();
            local.insert(item.clone(), *item_type);
            local.insert(acc.clone(), result.clone());
            infer_as(body, &local, p, &result)?;
            Ok(result)
        }
        Expr::Call(n, args) => {
            let f = crate::declarations::function(p, n)
                .ok_or_else(|| format!("unknown function {n}"))?;
            if args.len() != f.params.len() {
                return Err(format!("{n}: argument count mismatch"));
            }
            for (e, (_, t)) in args.iter().zip(&f.params) {
                infer_as(e, env, p, t)?;
            }
            Ok(f.result.clone())
        }
        _ => unreachable!("call typing dispatch"),
    }
}

/// These methods preserve the whole receiver type. Keep this context even
/// when a later pass only needs to distinguish lists from other collections.
/// In particular, defaulting a literal in an inner concat to u64 too early
/// can reject an otherwise valid chain with a declared List<u32> result.
pub fn method_receiver_context<'a>(name: &str, result: Option<&'a Type>) -> Option<&'a Type> {
    match name {
        "concat" | "filter" => result,
        _ => None,
    }
}

#[inline(never)]
fn infer_method(e: &Expr, env: &Env, p: &Program, want: Option<&Type>) -> LangResult<Type> {
    match e {
        Expr::Method(xs, n, args) => {
            let receiver = infer_context(xs, env, p, method_receiver_context(n, want))?;
            if matches!(receiver, Type::Buffer(_) | Type::Map(..)) {
                return crate::local_collections::infer_method(e, env, p, want, receiver);
            }
            if let Type::Option(inner) = &receiver {
                if n == "unwrap_or" {
                    return Err("Option.unwrap_or is only available in actions. In a pure function use match value { Some(x) => x, None => fallback, }".into());
                }
                if n == "ok_or" {
                    if args.len() != 1 {
                        return Err("Option.ok_or expects one error value".into());
                    }
                    return Ok(Type::Result(
                        inner.clone(),
                        Box::new(infer(&args[0], env, p)?),
                    ));
                }
            }
            if matches!(receiver, Type::Option(_) | Type::Result(..)) {
                if n == "fold" {
                    if args.len() != 2 {
                        return Err("variant fold requires both branch lambdas".into());
                    }
                    let (a, b) = match &receiver {
                        Type::Option(a) => (a.as_ref().clone(), Type::Unit),
                        Type::Result(a, b) => (a.as_ref().clone(), b.as_ref().clone()),
                        _ => unreachable!(),
                    };
                    let inputs = [a, b];
                    let mut output = want.cloned().or_else(|| {
                        args.iter().zip(&inputs).find_map(|(arg, input)| {
                            if let Expr::Lambda(var, body) = arg {
                                let mut local = env.clone();
                                local.insert(var.clone(), input.clone());
                                hint(body, &local, p)
                            } else {
                                None
                            }
                        })
                    });
                    for (arg, input) in args.iter().zip(inputs) {
                        let Expr::Lambda(var, body) = arg else {
                            return Err("variant fold requires branch lambdas".into());
                        };
                        let mut local = env.clone();
                        local.insert(var.clone(), input);
                        let result = infer_context(body, &local, p, output.as_ref())?;
                        if output.as_ref().is_some_and(|t| *t != result) {
                            return Err("variant fold branches must have equal result types".into());
                        }
                        output = Some(result);
                    }
                    return Ok(output.unwrap());
                }
                let inner = match (&receiver, n.as_str()) {
                    (Type::Option(a), "map")
                    | (Type::Result(a, _), "map")
                    | (Type::Result(_, a), "map_err") => a.as_ref(),
                    (Type::Option(_), _) => {
                        return Err(format!(
                        "unknown Option method '{n}'. Pure functions support map, fold and ok_or"
                    ))
                    }
                    _ => {
                        return Err(format!(
                        "unknown Result method '{n}'. Pure functions support map, map_err and fold"
                    ))
                    }
                };
                let [Expr::Lambda(var, body)] = args.as_slice() else {
                    return Err(format!("{n} expects one lambda argument"));
                };
                let mut local = env.clone();
                local.insert(var.clone(), inner.clone());
                let context = match (want, n.as_str()) {
                    (Some(Type::Option(a)), "map")
                    | (Some(Type::Result(a, _)), "map")
                    | (Some(Type::Result(_, a)), "map_err") => Some(a.as_ref()),
                    _ => None,
                };
                let out = infer_context(body, &local, p, context)?;
                if crate::local_collections::owned(&out, p) {
                    return Err("immutable variants cannot own temporary storage".into());
                }
                return Ok(match receiver {
                    Type::Option(_) => Type::Option(Box::new(out)),
                    Type::Result(a, b) => {
                        if n == "map" {
                            Type::Result(Box::new(out), b)
                        } else {
                            Type::Result(a, Box::new(out))
                        }
                    }
                    _ => unreachable!(),
                });
            }
            let Type::List(inner) = receiver else {
                return Err(format!("method {n} requires a list"));
            };
            if n == "concat" {
                if args.len() != 1 {
                    return Err("concat expects one list of the same element type".into());
                }
                let ty = Type::List(inner);
                infer_as(&args[0], env, p, &ty)?;
                return Ok(ty);
            }
            if n == "at_or" {
                if args.len() != 2 {
                    return Err("at_or expects index and fallback".into());
                }
                infer_as(&args[0], env, p, &Type::U32)?;
                infer_as(&args[1], env, p, &inner)?;
                return Ok(*inner);
            }
            if n == "drop" || n == "take" {
                if args.len() != 1 {
                    return Err("drop/take expect a count".into());
                };
                infer_as(&args[0], env, p, &Type::U32)?;
                return Ok(Type::List(inner));
            }
            if n == "scan" || n == "sort" {
                if !args.is_empty() || !is_word(&inner) {
                    return Err("scan/sort require integer list and no arguments".into());
                }
                return Ok(Type::List(inner));
            }
            if n == "zip" {
                if args.len() != 2 {
                    return Err("zip expects second list and nested lambda".into());
                }
                let Type::List(other) = infer(&args[0], env, p)? else {
                    return Err("zip needs list".into());
                };
                let Expr::Lambda(a, l) = &args[1] else {
                    return Err("zip lambda".into());
                };
                let Expr::Lambda(b, body) = l.as_ref() else {
                    return Err("zip nested lambda".into());
                };
                let mut local = env.clone();
                local.insert(a.clone(), *inner);
                local.insert(b.clone(), *other);
                let ctx = match want {
                    Some(Type::List(t)) => Some(&**t),
                    _ => None,
                };
                let ty = infer_context(body, &local, p, ctx)?;
                return Ok(Type::List(Box::new(ty)));
            }
            if !matches!(n.as_str(), "map" | "filter" | "map_indexed") {
                return Err(format!("unsupported collection method {n}"));
            }
            if args.len() != 1 {
                return Err(format!("{n} expects one lambda argument"));
            }
            if n == "map_indexed" {
                let Expr::Lambda(index, inner_lambda) = &args[0] else {
                    return Err("map_indexed index lambda".into());
                };
                let Expr::Lambda(var, body) = inner_lambda.as_ref() else {
                    return Err("map_indexed element lambda".into());
                };
                let mut local = env.clone();
                local.insert(index.clone(), Type::U32);
                local.insert(var.clone(), *inner);
                let ctx = match want {
                    Some(Type::List(t)) => Some(&**t),
                    _ => None,
                };
                return Ok(Type::List(Box::new(infer_context(body, &local, p, ctx)?)));
            }
            let Expr::Lambda(var, body) = &args[0] else {
                return Err(format!("{n} expects a lambda argument"));
            };
            let mut local = env.clone();
            local.insert(var.clone(), (*inner).clone());
            match n.as_str() {
                "map" => {
                    let output_want = match want {
                        Some(Type::List(t)) => Some(&**t),
                        _ => None,
                    };
                    let out = infer_context(body, &local, p, output_want)?;

                    Ok(Type::List(Box::new(out)))
                }
                "filter" => {
                    infer_as(body, &local, p, &Type::Bool)?;
                    Ok(Type::List(inner))
                }
                _ => Err(format!("unsupported collection method {n}")),
            }
        }
        _ => unreachable!("method typing dispatch"),
    }
}
