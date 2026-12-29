//! General temporary-storage typing and affine use checking, not algorithm rules.
use crate::{
    check::{self, Env},
    syntax::*,
    LangResult,
};
use std::collections::{BTreeMap, BTreeSet};

mod readonly;
pub use readonly::readonly_map_parameter;

pub fn key_type(t: &Type) -> bool {
    matches!(t, Type::U32 | Type::U64 | Type::I32 | Type::Bool)
}
pub fn owned(t: &Type, p: &Program) -> bool {
    fn walk(t: &Type, p: &Program, seen: &mut BTreeSet<String>) -> bool {
        match t {
            Type::Buffer(_) | Type::Map(..) => true,
            Type::List(t) | Type::Option(t) | Type::Vector(t, _) => walk(t, p, seen),
            Type::Result(a, b) | Type::Table(a, b) => walk(a, p, seen) || walk(b, p, seen),
            Type::Named(n) => crate::declarations::record_owns(p, n).unwrap_or_else(|| {
                seen.insert(n.clone()) && p.records.get(n)
                    .is_some_and(|fs| fs.iter().any(|(_, t)| walk(t, p, seen)))
            }),
            _ => false,
        }
    }
    walk(t, p, &mut BTreeSet::new())
}
pub fn needed(p: &Program) -> bool {
    fn expr(e: &Expr) -> bool {
        match e {
            Expr::Call(n, a) => {
                [
                    "repeat_until",
                    "buffer",
                    "buffer_fill",
                    "length",
                    "parallel_map",
                ]
                .contains(&n.as_str())
                    || a.iter().any(expr)
            }
            Expr::Method(x, _, a) => {
                matches!(x.as_ref(), Expr::Var(n) if n=="Buffer" || n=="Map")
                    || expr(x)
                    || a.iter().any(expr)
            }
            Expr::Let(_, _, a, b) | Expr::Binary(_, a, b) => expr(a) || expr(b),
            Expr::Lambda(_, b) | Expr::Neg(b) | Expr::Field(b, _) => expr(b),
            Expr::Record(_, fs) => fs.iter().any(|(_, e)| expr(e)),
            _ => false,
        }
    }
    p.events
        .values()
        .chain(p.states.iter().map(|s| &s.ty))
        .chain(p.keeps.iter().map(|s| &s.ty))
        .chain(p.actions.iter().flat_map(|a| {
            a.params
                .iter()
                .map(|(_, t)| t)
                .chain(std::iter::once(&a.result))
        }))
        .any(|t| owned(t, p))
        || p.records
            .values()
            .any(|fs| fs.iter().any(|(_, t)| owned(t, p)))
        || p.functions.iter().any(|f| {
            owned(&f.result, p) || f.params.iter().any(|(_, t)| owned(t, p)) || expr(&f.body)
        })
}

pub fn infer(e: &Expr, env: &Env, p: &Program, want: Option<&Type>) -> Option<LangResult<Type>> {
    infer_with_receiver(e, env, p, want, None)
}
pub fn infer_method(
    e: &Expr,
    env: &Env,
    p: &Program,
    want: Option<&Type>,
    receiver: Type,
) -> LangResult<Type> {
    infer_with_receiver(e, env, p, want, Some(receiver)).expect("temporary method")
}
fn infer_with_receiver(
    e: &Expr,
    env: &Env,
    p: &Program,
    want: Option<&Type>,
    receiver: Option<Type>,
) -> Option<LangResult<Type>> {
    let handled = match e {
        Expr::Call(n, _) => [
            "repeat_until",
            "buffer",
            "buffer_fill",
            "length",
            "parallel_map",
        ]
        .contains(&n.as_str()),
        Expr::Method(x, _, _) => {
            matches!(x.as_ref(),Expr::Var(n) if n=="Buffer" || n=="Map")
                || receiver
                    .as_ref()
                    .is_some_and(|t| matches!(t, Type::Buffer(_) | Type::Map(..)))
        }
        _ => false,
    };
    if !handled {
        return None;
    }
    Some((|| match e {
        Expr::Call(n, a) if n == "parallel_map" => {
            if a.len() != 3 {
                return Err("parallel_map expects list, grain and indexed callback".into());
            }
            crate::parallel::map_type(&a[0], &a[1], &a[2], env, p, want, false)
        }
        Expr::Call(n, a) if n == "length" => {
            if a.len() != 1 || !matches!(check::infer(&a[0], env, p)?, Type::List(_)) {
                return Err("length expects one list".into());
            }
            Ok(Type::U32)
        }
        Expr::Call(n, a) if n == "repeat_until" => {
            if a.len() != 4 {
                return Err("repeat_until expects limit, initial, stop lambda and nested index/accumulator step lambda".into());
            }
            check::infer_as(&a[0], env, p, &Type::U32)?;
            let t = check::infer_context(&a[1], env, p, want)?;
            let Expr::Lambda(acc, stop) = &a[2] else {
                return Err("repeat_until requires stop lambda".into());
            };
            let mut ts = env.clone();
            ts.insert(acc.clone(), t.clone());
            check::infer_as(stop, &ts, p, &Type::Bool)?;
            let Expr::Lambda(i, l) = &a[3] else {
                return Err("repeat_until requires index lambda".into());
            };
            let Expr::Lambda(acc, step) = l.as_ref() else {
                return Err("repeat_until requires accumulator lambda".into());
            };
            ts = env.clone();
            ts.insert(i.clone(), Type::U32);
            ts.insert(acc.clone(), t.clone());
            check::infer_as(step, &ts, p, &t)?;
            Ok(t)
        }
        Expr::Call(n, a) if n == "buffer" => {
            if a.len() != 1 {
                return Err("buffer expects one list".into());
            }
            let context = match want {
                Some(Type::Buffer(t)) => Some(Type::List(t.clone())),
                _ => None,
            };
            let Type::List(t) = check::infer_context(&a[0], env, p, context.as_ref())? else {
                return Err("buffer requires list".into());
            };
            if owned(&t, p) {
                return Err("buffer elements cannot own temporary storage".into());
            }
            Ok(Type::Buffer(t))
        }
        Expr::Call(n, a) if n == "buffer_fill" => {
            if a.len() != 2 {
                return Err("buffer_fill expects length and value".into());
            }
            check::infer_as(&a[0], env, p, &Type::U32)?;
            let ctx = match want {
                Some(Type::Buffer(t)) => Some(t.as_ref()),
                _ => None,
            };
            let t = check::infer_context(&a[1], env, p, ctx)?;
            if owned(&t, p) {
                return Err("buffer elements cannot own temporary storage".into());
            }
            Ok(Type::Buffer(Box::new(t)))
        }
        Expr::Method(x, n, a) => {
            if matches!(x.as_ref(),Expr::Var(v) if v=="Buffer" || v=="Map") {
                if n != "empty" || !a.is_empty() {
                    return Err("temporary constructor requires empty()".into());
                }
                let t = want.ok_or("empty temporary collection requires type annotation")?;
                if !matches!((x.as_ref(),t),(Expr::Var(v),Type::Buffer(_)) if v=="Buffer")
                    && !matches!((x.as_ref(),t),(Expr::Var(v),Type::Map(..)) if v=="Map")
                {
                    return Err("temporary constructor type mismatch".into());
                }
                crate::statecheck::validate_type(t, p)?;
                return Ok(t.clone());
            }
            let t = match receiver {
                Some(t) => t,
                None => check::infer(x, env, p)?,
            };
            if n == "len" && a.is_empty() {
                return Ok(Type::U32);
            }
            match &t {
                Type::Buffer(inner) => match n.as_str() {
                    "borrow_range" if a.len()==3 => {
                        check::infer_as(&a[0],env,p,&Type::U32)?;
                        check::infer_as(&a[1],env,p,&Type::U32)?;
                        let Expr::Lambda(name,body)=&a[2] else {return Err("borrow_range requires a scoped callback".into());};
                        let mut local=env.clone();local.insert(name.clone(),t.clone());
                        let result=check::infer_context(body,&local,p,want)?;
                        if owned(&result,p) {return Err("borrow_range cannot return temporary owners".into());}
                        return Ok(result);
                    }
                    "map" | "map_indexed" | "filter" if a.len() == 1 => {
                        let params = if n != "map_indexed" {
                            vec![*inner.clone()]
                        } else {
                            vec![Type::U32, *inner.clone()]
                        };
                        let mut body = &a[0];
                        let mut local = env.clone();
                        for t in params {
                            let Expr::Lambda(name, next) = body else {
                                return Err("buffer map callback".into());
                            };
                            local.insert(name.clone(), t);
                            body = next;
                        }
                        check::infer_as(
                            body,
                            &local,
                            p,
                            if n == "filter" { &Type::Bool } else { inner },
                        )?;
                    }
                    "scan" if a.is_empty() && check::is_number(inner) => {}
                    "map_parallel" if a.len() == 2 => {
                        return crate::parallel::map_type(x, &a[0], &a[1], env, p, want, true)
                    }
                    "append" if a.len() == 1 => {
                        check::infer_as(&a[0], env, p, &t)?;
                    }
                    "split_at" if a.len() == 2 => {
                        check::infer_as(&a[0], env, p, &Type::U32)?;
                        let Expr::Lambda(left, rest) = &a[1] else {
                            return Err("split_at requires two owner lambdas".into());
                        };
                        let Expr::Lambda(right, body) = rest.as_ref() else {
                            return Err("split_at requires two owner lambdas".into());
                        };
                        if left == right {
                            return Err("split_at owner names must differ".into());
                        };
                        let mut local = env.clone();
                        local.insert(left.clone(), t.clone());
                        local.insert(right.clone(), t.clone());
                        check::infer_as(body, &local, p, &t)?;
                    }
                    "at_or" if a.len() == 2 => {
                        check::infer_as(&a[0], env, p, &Type::U32)?;
                        check::infer_as(&a[1], env, p, inner)?;
                        return Ok(*inner.clone());
                    }
                    "set" if a.len() == 2 => {
                        check::infer_as(&a[0], env, p, &Type::U32)?;
                        check::infer_as(&a[1], env, p, inner)?;
                    }
                    "swap" if a.len() == 2 => {
                        for e in a {
                            check::infer_as(e, env, p, &Type::U32)?;
                        }
                    }
                    "copy_within" if a.len() == 3 => {
                        for e in a {
                            check::infer_as(e, env, p, &Type::U32)?;
                        }
                    }
                    "fill_range" if a.len() == 3 => {
                        check::infer_as(&a[0], env, p, &Type::U32)?;
                        check::infer_as(&a[1], env, p, &Type::U32)?;
                        check::infer_as(&a[2], env, p, inner)?;
                    }
                    "push" if a.len() == 1 => {
                        check::infer_as(&a[0], env, p, inner)?;
                    }
                    "pop" if a.is_empty() => (),
                    "truncate" if a.len() == 1 => {
                        check::infer_as(&a[0], env, p, &Type::U32)?;
                    }
                    "freeze" if a.is_empty() => return Ok(Type::List(inner.clone())),
                    _ => return Err(format!("invalid Buffer method or arity: {n}")),
                },
                Type::Map(k, v) => match n.as_str() {
                    "get_or" if a.len() == 2 => {
                        check::infer_as(&a[0], env, p, k)?;
                        check::infer_as(&a[1], env, p, v)?;
                        return Ok(*v.clone());
                    }
                    "contains" if a.len() == 1 => {
                        check::infer_as(&a[0], env, p, k)?;
                        return Ok(Type::Bool);
                    }
                    "set" if a.len() == 2 => {
                        check::infer_as(&a[0], env, p, k)?;
                        check::infer_as(&a[1], env, p, v)?;
                    }
                    "remove" if a.len() == 1 => {
                        check::infer_as(&a[0], env, p, k)?;
                    }
                    "keys" if a.is_empty() => return Ok(Type::List(k.clone())),
                    "values" if a.is_empty() => return Ok(Type::List(v.clone())),
                    _ => return Err(format!("invalid Map method or arity: {n}")),
                },
                _ => return Err("temporary collection type required".into()),
            }
            Ok(t)
        }
        _ => unreachable!(),
    })())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CaptureMode {
    Ordinary,
    Once,
    ListMap,
    Parallel,
}

#[derive(Clone, Default)]
struct Uses {
    // Binding identities, so rebinding a name cannot inherit a capture loan.
    map_captures: BTreeSet<String>,
    parallel: bool,
    ids: BTreeMap<String, String>,
    moved: BTreeSet<String>,
    next: usize,
}
/// Lexical callback loans preserve ownership: an affine formal can be borrowed
/// only if the admitted callback does not consume it or any of its fields.
/// This is an emission fact, not authority to replace a source computation.
pub fn callback_parameter_loans(e:&Expr,env:&Env,p:&Program,params:&[Type],result:&Type)->LangResult<Vec<bool>>{
    let mut uses=Uses::default();
    for name in env.keys(){uses.bind(name);}
    let mut ts=env.clone();let mut body=e;let mut ids=Vec::new();
    for t in params {
        let Expr::Lambda(name,nested)=body else{return Err("callback lambda".into());};
        uses.bind(name);ids.push(uses.ids[name].clone());ts.insert(name.clone(),t.clone());body=nested;
    }
    uses.walk(body,&ts,p,Some(result),false)?;
    Ok(ids.iter().map(|id| !uses.conflicts(id, true)).collect())
}
impl Uses {
    fn bind(&mut self, n: &str) {
        let id = format!("b{}", self.next);
        self.next += 1;
        self.ids.insert(n.into(), id);
    }
    fn path(&self, e: &Expr) -> Option<String> {
        match e {
            Expr::Var(n) => self.ids.get(n).cloned(),
            Expr::Field(x, n) => self.path(x).map(|s| format!("{s}.{n}")),
            _ => None,
        }
    }
    /// A whole-value use conflicts with a move of any component. A field
    /// read conflicts with a move of the same path or one of its ancestors.
    fn conflicts(&self, path: &str, whole: bool) -> bool {
        if self.moved.is_empty() {
            return false;
        }
        if self.moved.contains(path)
            || path.match_indices('.').any(|(end, _)| self.moved.contains(&path[..end]))
        {
            return true;
        }
        if !whole {
            return false;
        }
        // All descendants are contiguous in the ordered set. Include the
        // separator so b1 cannot match b10, nor a field x its sibling xy.
        use std::ops::Bound::{Included, Unbounded};
        let prefix = format!("{path}.");
        self.moved.range::<str, _>((Included(prefix.as_str()), Unbounded))
            .next()
            .is_some_and(|m| m.starts_with(&prefix))
    }
    fn use_path(&mut self, path: &str, consume: bool) -> LangResult<()> {
        if self.conflicts(path, consume) {
            return Err(format!("owned temporary storage used after move at {path}"));
        }
        if consume {
            self.moved.insert(path.into());
        }
        Ok(())
    }
    fn walk(
        &mut self,
        e: &Expr,
        env: &Env,
        p: &Program,
        want: Option<&Type>,
        borrow: bool,
    ) -> LangResult<()> {
        let t = check::infer_context(e, env, p, want)?;
        crate::statecheck::validate_type(&t, p)?;
        if matches!(e, Expr::Field(x, _) if matches!(x.as_ref(), Expr::Var(n) if p.enums.contains_key(n) && !env.contains_key(n)))
        {
            return Ok(());
        }
        if let Some(path) = self.path(e) {
            return self.use_path(&path, !borrow && owned(&t, p));
        }
        match e {
            Expr::Let(..) => {
                // infer_context has already checked this whole chain. Its
                // tail has the same result context as the chain. Reuse it
                // exactly while that context stays unchanged, preserving all
                // initializer checks, moves and lexical binding identities.
                let mut local = env.clone();
                let mut bindings = Vec::new();
                let mut rest = e;
                while let Expr::Let(name, annotation, value, tail) = rest {
                    let ty = check::infer_context(value, &local, p, annotation.as_deref())?;
                    self.walk(value, &local, p, Some(&ty), false)?;
                    bindings.push((name, self.ids.get(name).cloned()));
                    self.bind(name);
                    local.insert(name.clone(), ty);
                    rest = tail;
                    if want != Some(&t) {
                        break;
                    }
                }
                self.walk(rest, &local, p, Some(&t), borrow)?;
                for (name, previous) in bindings.into_iter().rev() {
                    if let Some(id) = previous {
                        self.ids.insert(name.clone(), id);
                    } else {
                        self.ids.remove(name);
                    }
                }
            }
            Expr::Call(n, a) if n == "parallel_map" => {
                let Type::List(inner) = check::infer(&a[0], env, p)? else {
                    unreachable!()
                };
                let Type::List(out) = &t else { unreachable!() };
                self.walk(&a[0], env, p, None, false)?;
                self.walk(&a[1], env, p, Some(&Type::U32), false)?;
                self.callback_mode(&a[2], env, p, &[Type::U32, *inner], out, false, CaptureMode::Parallel)?;
            }
            Expr::Call(n, a) if n == "choose" => {
                self.walk(&a[0], env, p, Some(&Type::Bool), false)?;
                let mut right = self.clone();
                self.walk(&a[1], env, p, Some(&t), borrow)?;
                right.walk(&a[2], env, p, Some(&t), borrow)?;
                self.moved.extend(right.moved);
                self.next = self.next.max(right.next);
            }
            Expr::Call(n, a) if n == "repeat" || n == "repeat_until" => {
                self.walk(&a[0], env, p, Some(&Type::U32), false)?;
                self.walk(&a[1], env, p, Some(&t), false)?;
                if n == "repeat_until" {
                    self.callback(&a[2], env, p, &[t.clone()], &Type::Bool, true)?;
                }
                self.callback(
                    a.last().unwrap(),
                    env,
                    p,
                    &[Type::U32, t.clone()],
                    &t,
                    false,
                )?;
            }
            Expr::Method(x, n, a) => {
                if matches!(x.as_ref(),Expr::Var(v) if v=="Buffer" || v=="Map") {
                    return Ok(());
                }
                let xt = check::infer_context(x, env, p, check::method_receiver_context(n, Some(&t)))?;
                let read =
                    ["len", "at_or", "get_or", "contains", "keys", "values", "borrow_range"].contains(&n.as_str());
                self.walk(x, env, p, Some(&xt), read)?;
                if n=="borrow_range" && matches!(&xt,Type::Buffer(_)) {
                    let owner=self.path(x);
                    self.walk(&a[0],env,p,Some(&Type::U32),false)?;
                    self.walk(&a[1],env,p,Some(&Type::U32),false)?;
                    if owner.is_some_and(|path| self.conflicts(&path, true)) {
                        return Err("borrow_range parameters cannot consume the borrowed owner".into());
                    }
                    self.callback(&a[2],env,p,&[xt.clone()],&t,true)?;
                    return Ok(());
                }
                if n == "fold" && matches!(xt, Type::Option(_) | Type::Result(..)) {
                    let (left, right) = match xt {
                        Type::Option(a) => (*a, Type::Unit),
                        Type::Result(a, b) => (*a, *b),
                        _ => unreachable!(),
                    };
                    let mut second = self.clone();
                    self.once_callback(&a[0], env, p, &[left], &t)?;
                    second.once_callback(&a[1], env, p, &[right], &t)?;
                    self.moved.extend(second.moved);
                    self.next = self.next.max(second.next);
                    return Ok(());
                }
                if matches!(&xt, Type::Buffer(_))
                    && ["map", "map_indexed", "filter"].contains(&n.as_str())
                {
                    let Type::Buffer(inner) = &xt else {
                        unreachable!()
                    };
                    let params = if n != "map_indexed" {
                        vec![*inner.clone()]
                    } else {
                        vec![Type::U32, *inner.clone()]
                    };
                    self.callback(
                        &a[0],
                        env,
                        p,
                        &params,
                        if n == "filter" { &Type::Bool } else { inner },
                        false,
                    )?;
                    return Ok(());
                }
                if n == "map_parallel" {
                    let Type::Buffer(inner) = &xt else {
                        unreachable!()
                    };
                    self.walk(&a[0], env, p, Some(&Type::U32), false)?;
                    self.callback_mode(&a[1], env, p, &[Type::U32, *inner.clone()], inner, false, CaptureMode::Parallel)?;
                    return Ok(());
                }
                if n == "split_at" {
                    self.walk(&a[0], env, p, Some(&Type::U32), false)?;
                    self.callback(&a[1], env, p, &[xt.clone(), xt.clone()], &xt, false)?;
                    return Ok(());
                }
                if let Type::Option(inner) = &xt {
                    if n == "ok_or" {
                        self.walk(&a[0], env, p, None, false)?;
                        return Ok(());
                    }
                    let Type::Option(out) = &t else {
                        return Err("option map type".into());
                    };
                    self.callback(&a[0], env, p, &[*inner.clone()], out, false)?;
                    return Ok(());
                }
                if let Type::Result(ok, error) = &xt {
                    let Type::Result(out_ok, out_error) = &t else {
                        return Err("result map type".into());
                    };
                    let (input, out) = if n == "map_err" {
                        (error, out_error)
                    } else {
                        (ok, out_ok)
                    };
                    self.callback(&a[0], env, p, &[*input.clone()], out, false)?;
                    return Ok(());
                }
                let args_types: Vec<Type> = match xt {
                    Type::Buffer(inner) => match n.as_str() {
                        "at_or" | "set" => vec![Type::U32, *inner],
                        "swap" => vec![Type::U32, Type::U32],
                        "copy_within" => vec![Type::U32, Type::U32, Type::U32],
                        "fill_range" => vec![Type::U32, Type::U32, *inner],
                        "push" => vec![*inner],
                        "truncate" => vec![Type::U32],
                        "append" => vec![t.clone()],
                        _ => vec![],
                    },
                    Type::Map(k, v) => match n.as_str() {
                        "get_or" | "set" => vec![*k, *v],
                        "contains" | "remove" => vec![*k],
                        _ => vec![],
                    },
                    Type::List(inner) => match n.as_str() {
                        "filter" => {
                            self.callback(&a[0], env, p, &[*inner], &Type::Bool, false)?;
                            return Ok(());
                        }
                        "map" | "map_indexed" => {
                            let Type::List(out) = &t else { unreachable!() };
                            let params = if n == "map" { vec![*inner] } else { vec![Type::U32, *inner] };
                            self.callback_mode(&a[0], env, p, &params, out, false, CaptureMode::ListMap)?;
                            return Ok(());
                        }
                        "zip" => {
                            let Type::List(other) = check::infer(&a[0], env, p)? else {
                                unreachable!()
                            };
                            self.walk(&a[0], env, p, None, false)?;
                            let Type::List(out) = &t else { unreachable!() };
                            self.callback(&a[1], env, p, &[*inner, *other], out, false)?;
                            return Ok(());
                        }
                        // A computed list or count can move a captured map,
                        // including while evaluating a later call argument.
                        "concat" => vec![Type::List(inner)],
                        "drop" | "take" => vec![Type::U32],
                        "at_or" => vec![Type::U32, *inner],
                        _ => vec![],
                    },
                    _ => vec![],
                };
                for (a, t) in a.iter().zip(args_types.iter()) {
                    self.walk(a, env, p, Some(t), false)?;
                }
            }
            Expr::Call(n, a) if n == "fold_until" => {
                self.walk(&a[0], env, p, None, false)?;
                self.walk(&a[1], env, p, Some(&t), false)?;
                let Type::List(inner) = check::infer(&a[0], env, p)? else {
                    unreachable!()
                };
                self.callback(
                    &a[2],
                    env,
                    p,
                    &[(*inner).clone(), t.clone()],
                    &Type::Bool,
                    // The step still receives this owner after the stop
                    // observation, including on the terminal item.
                    true,
                )?;
                self.callback(&a[3], env, p, &[*inner, t.clone()], &t, false)?;
            }
            Expr::Call(n, a) if n == "foldr" || n == "foldl" => {
                self.walk(&a[0], env, p, None, false)?;
                self.walk(&a[1], env, p, Some(&t), false)?;
                let Type::List(inner) = check::infer(&a[0], env, p)? else {
                    unreachable!()
                };
                self.callback(&a[2], env, p, &[*inner, t.clone()], &t, false)?;
            }
            Expr::Call(n, a) => {
                let ts = if let Some(f) = crate::declarations::function(p, n) {
                    f.params.iter().map(|(_, t)| t.clone()).collect::<Vec<_>>()
                } else if crate::word::primitive(n) {
                    crate::word::arguments(n, &t)
                } else if crate::primitives::primitive(n) {
                    let first = if crate::primitives::bit_count(n) {
                        a.first().map(|e|check::infer(e,env,p)).transpose()?
                    } else {None};
                    crate::primitives::signature(n,first.as_ref())?.0
                } else if n == "buffer" {
                    let Type::Buffer(t) = &t else { unreachable!() };
                    vec![Type::List(t.clone())]
                } else if n == "buffer_fill" {
                    let Type::Buffer(t) = &t else { unreachable!() };
                    vec![Type::U32, *t.clone()]
                } else if n == "list" {
                    let Type::List(inner) = &t else {
                        unreachable!()
                    };
                    vec![*inner.clone(); a.len()]
                } else if ["Some", "Ok", "Err"].contains(&n.as_str()) {
                    vec![match (&t, n.as_str()) {
                        (Type::Option(t), "Some")
                        | (Type::Result(t, _), "Ok")
                        | (Type::Result(_, t), "Err") => *t.clone(),
                        _ => return Err("variant constructor type".into()),
                    }]
                } else {
                    a.iter()
                        .map(|e| {
                            check::infer_context(
                                e,
                                env,
                                p,
                                if check::is_number(&t) { Some(&t) } else { None },
                            )
                        })
                        .collect::<LangResult<Vec<_>>>()?
                };
                for (i, (e, t)) in a.iter().zip(&ts).enumerate() {
                    // Only lend a captured place. Computed arguments and ordinary
                    // transfers still move. A competing move of the same place
                    // or its owner fails here or at the callback boundary.
                    let lend = matches!(t, Type::Map(..))
                        && !self.map_captures.is_empty()
                        && crate::collection_facts::lexical_projection(e)
                            .and_then(|(root, _)| self.ids.get(root))
                            .is_some_and(|id| self.map_captures.contains(id))
                        && crate::declarations::function(p, n)
                            .is_some_and(|f| readonly_map_parameter(p, f, i));
                    self.walk(e, env, p, Some(t), lend)?;
                }
            }
            Expr::Binary(_, a, b) => {
                let at = if check::is_number(&t) {
                    t.clone()
                } else {
                    check::hint(a, env, p)
                        .or_else(|| check::hint(b, env, p))
                        .unwrap_or(check::infer(a, env, p)?)
                };
                self.walk(a, env, p, Some(&at), false)?;
                // A possible move on the right of && or || must be counted
                // after the expression. The skipped branch adds no moves.
                self.walk(b, env, p, Some(&at), false)?;
            }
            Expr::Record(n, fs) => {
                let mut slots = crate::record_fields::RecordFields::new(&p.records[n]);
                for (k, e) in fs {
                    let field = slots.visit(k).ok_or("unknown record field")?;
                    self.walk(e, env, p, Some(field.ty), false)?;
                }
            }
            Expr::Field(x, _) => self.walk(x, env, p, None, borrow || !owned(&t, p))?,
            Expr::Neg(x) => {
                if !matches!((&t, x.as_ref()), (Type::I32, Expr::Num(2147483648))) {
                    self.walk(x, env, p, Some(&t), false)?;
                }
            }
            _ => (),
        }
        Ok(())
    }
    fn callback(
        &mut self,
        e: &Expr,
        env: &Env,
        p: &Program,
        params: &[Type],
        result: &Type,
        borrow_acc: bool,
    ) -> LangResult<()> {
        self.callback_mode(e,env,p,params,result,borrow_acc,CaptureMode::Ordinary)
    }
    /// Variant folds select exactly one arm and invoke it once. Owned result
    /// carriers may consume captures; plain observations remain readonly,
    /// including the callbacks used by source pre/postcondition checks.
    fn once_callback(&mut self,e:&Expr,env:&Env,p:&Program,params:&[Type],result:&Type)->LangResult<()> {
        let mode = if owned(result, p) { CaptureMode::Once } else { CaptureMode::Ordinary };
        self.callback_mode(e,env,p,params,result,false,mode)
    }
    fn callback_mode(&mut self,e:&Expr,env:&Env,p:&Program,params:&[Type],result:&Type,borrow_acc:bool,mode:CaptureMode)->LangResult<()> {
        let consume_captures = mode == CaptureMode::Once;
        let mut local = self.clone();
        local.parallel |= mode == CaptureMode::Parallel;
        local.map_captures.clear();
        if mode == CaptureMode::ListMap && !local.parallel {
            local.map_captures.extend(self.ids.values().cloned());
        }
        let mut ts = env.clone();
        let mut body = e;
        let mut borrowed_id = None;
        for t in params {
            let Expr::Lambda(n, b) = body else {
                return Err("callback lambda".into());
            };
            local.bind(n);
            if borrow_acc {
                borrowed_id = local.ids.get(n).cloned();
            }
            ts.insert(n.clone(), t.clone());
            body = b;
        }
        local.walk(body, &ts, p, Some(result), false)?;
        // Only the local copy changes during callback checking. Accumulate
        // transfers separately so an error cannot partially consume a capture.
        let mut transfer = Vec::new();
        for moved in local.moved.difference(&self.moved) {
            // Binding identities come from bind() and never contain a dot.
            let root = moved.split_once('.').map_or(moved.as_str(), |(id, _)| id);
            let captured = self.ids.values().any(|id| id == root);
            if (!consume_captures && captured) || borrowed_id.as_deref() == Some(root) {
                return Err(
                    "callback cannot consume captured or borrowed temporary storage".into(),
                );
            }
            if captured {
                transfer.push(moved.clone());
            }
        }
        self.moved.extend(transfer);
        self.next = self.next.max(local.next);
        Ok(())
    }
}
pub fn check_ownership(p: &Program) -> LangResult<()> {
    // Fast path preserves the existing checker cost for programs without locals.
    if !needed(p) {
        return Ok(());
    }

    for f in &p.functions {
        let env = check::params_env(&f.params)?;
        let mut uses = Uses::default();
        for (n, _) in &f.params {
            uses.bind(n);
        }
        uses.walk(&f.body, &env, p, Some(&f.result), false)
            .map_err(|error| format!("function {}: {error}", f.name))?;
    }
    for t in p
        .events
        .values()
        .chain(p.states.iter().map(|s| &s.ty))
        .chain(p.keeps.iter().map(|s| &s.ty))
        .chain(p.actions.iter().flat_map(|a| {
            a.params
                .iter()
                .map(|(_, t)| t)
                .chain(std::iter::once(&a.result))
        }))
    {
        if owned(t, p) {
            return Err(
                "temporary storage cannot escape into actions, state, keeps or events".into(),
            );
        }
    }
    fn action_expr(e: &Expr, p: &Program) -> LangResult<()> {
        match e {
            Expr::Call(n, a) => {
                if crate::declarations::function(p, n).is_some_and(|f| {
                    owned(&f.result, p) || f.params.iter().any(|(_, t)| owned(t, p))
                }) {
                    return Err("temporary helpers cannot escape into action execution".into());
                }
                for e in a {
                    action_expr(e, p)?;
                }
            }
            Expr::Method(x, _, a) => {
                action_expr(x, p)?;
                for e in a {
                    action_expr(e, p)?;
                }
            }
            Expr::Let(_, _, a, b) | Expr::Binary(_, a, b) => {
                action_expr(a, p)?;
                action_expr(b, p)?;
            }
            Expr::Field(x, _) | Expr::Lambda(_, x) | Expr::Neg(x) | Expr::Try(x) => {
                action_expr(x, p)?
            }
            Expr::Record(_, fs) => {
                for (_, e) in fs {
                    action_expr(e, p)?;
                }
            }
            _ => (),
        }
        Ok(())
    }
    fn actions(body: &[Statement], p: &Program) -> LangResult<()> {
        for s in body {
            match s {
                Statement::If(e, a, b) => {
                    action_expr(e, p)?;
                    actions(a, p)?;
                    actions(b, p)?;
                }
                Statement::Let(_, _, e)
                | Statement::Return(e)
                | Statement::Expr(e)
                | Statement::Emit(_, e) => action_expr(e, p)?,
            }
        }
        Ok(())
    }
    for a in &p.actions {
        actions(&a.body, p)?;
    }
    for k in &p.keeps {
        action_expr(&k.value, p)?;
    }
    Ok(())
}

#[cfg(test)]
mod path_tests {
    use super::*;

    #[test]
    fn indexed_moves_match_a_full_scan_at_component_boundaries() {
        let paths = [
            "b1", "b10", "b1.x", "b1.xy", "b1.x.y", "b1.x.y2", "b10.x",
            "b1.Δ", "b1.Δ.z", "b1.x$", "b1.x_",
        ];
        for mask in 0..1usize << paths.len() {
            let mut uses = Uses::default();
            for (i, path) in paths.iter().enumerate() {
                if mask & (1 << i) != 0 {
                    uses.moved.insert(path.to_string());
                }
            }
            for path in paths {
                for whole in [false, true] {
                    let scan = uses.moved.iter().any(|m| {
                        m == path
                            || path.starts_with(&format!("{m}."))
                            || (whole && m.starts_with(&format!("{path}.")))
                    });
                    assert_eq!(uses.conflicts(path, whole), scan, "{mask} {path} {whole}");
                }
            }
        }
    }
}
