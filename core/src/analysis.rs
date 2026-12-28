//! Shared structural and lexical analysis. This module grants no rewrite authority.
use crate::{core::{Expr,Type,Program,Statement}, LangResult};
use std::collections::{BTreeMap,BTreeSet};

/// Append immediate children in source order. Reuse the traversal stack
/// instead of allocating a new child vector at every internal node.
fn append_children<'a>(e: &'a Expr, stack: &mut Vec<&'a Expr>) {
    match e {
        Expr::Let(_, _, a, b) | Expr::Binary(_, a, b) => {
            stack.push(a);
            stack.push(b);
        }
        Expr::Lambda(_, a) | Expr::Neg(a) | Expr::Field(a, _) | Expr::Try(a) => stack.push(a),
        Expr::Call(_, args) => stack.extend(args),
        Expr::Method(receiver, _, args) => {
            stack.push(receiver);
            stack.extend(args);
        }
        Expr::Record(_, fields) => stack.extend(fields.iter().map(|(_, e)| e)),
        Expr::Num(_)
        | Expr::Float(_)
        | Expr::Double(_)
        | Expr::Bool(_)
        | Expr::String(_)
        | Expr::Unit
        | Expr::Var(_) => (),
    }
}

/// Immediate children in source evaluation order. Exhaustive over executable IR.
pub fn children(e: &Expr) -> Vec<&Expr> {
    let mut result = Vec::new();
    append_children(e, &mut result);
    result
}

/// Visit in source order. An incomplete walk returns no count; consumers
/// must discard any partial observations in that case.
pub(crate) fn walk_bounded(e: &Expr, limit: usize, mut visit: impl FnMut(&Expr)) -> Option<usize> {
    let mut pending = vec![e];
    let mut count = 0;
    while let Some(e) = pending.pop() {
        if count == limit {
            return None;
        }
        count += 1;
        visit(e);
        let start = pending.len();
        append_children(e, &mut pending);
        pending[start..].reverse();
    }
    Some(count)
}

/// Iterative traversal: source nesting cannot exhaust the analysis call stack.
pub fn walk(e: &Expr, visit: impl FnMut(&Expr)) {
    let _ = walk_bounded(e, usize::MAX, visit);
}

pub fn node_count(e: &Expr, limit: usize) -> Option<usize> {
    walk_bounded(e, limit, |_| {})
}

/// Executable names needed by one function after source elaboration. This is
/// dependency analysis, not an equality, effect summary or admission witness.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct FunctionDependencies {
    pub functions: BTreeSet<String>,
    pub named_types: BTreeSet<String>,
}

/// Follow direct calls, signatures, local annotations, constructors and enum
/// constants. Lexical bindings distinguish enum constants from record fields.
/// No declarations or contracts are erased, and no source body is evaluated.
/// Work exhaustion returns an error rather than a partial dependency set.
pub fn function_dependencies(p: &Program, root: &str, limit: usize) -> LangResult<FunctionDependencies> {
    fn spend(remaining: &mut usize) -> LangResult<()> {
        *remaining = remaining.checked_sub(1).ok_or("function dependency work budget exceeded")?;
        Ok(())
    }
    enum ScopeTask<'a> { Expression(&'a Expr), Bind(&'a str), Unbind(&'a str) }
    enum TypeTask<'a> { Type(&'a Type), Name(&'a str) }
    let mut remaining = limit;
    let mut index = BTreeMap::new();
    for f in &p.functions {
        spend(&mut remaining)?;
        if index.insert(f.name.as_str(), f).is_some() {
            return Err("duplicate function in dependency analysis".into());
        }
    }
    let mut ids = BTreeSet::new();
    for id in &p.ids { spend(&mut remaining)?; ids.insert(id.as_str()); }
    let first = *index.get(root).ok_or("unknown function dependency root")?;
    let mut pending = vec![first];
    let mut scheduled = BTreeSet::from([first.name.as_str()]);
    let mut types = Vec::new();
    let mut result = FunctionDependencies::default();
    while let Some(f) = pending.pop() {
        spend(&mut remaining)?;
        result.functions.insert(f.name.clone());
        let mut scope = BTreeMap::<&str, usize>::new();
        for (name, t) in &f.params {
            spend(&mut remaining)?;
            *scope.entry(name).or_default() += 1;
            types.push(TypeTask::Type(t));
        }
        types.push(TypeTask::Type(&f.result));
        let mut tasks = vec![ScopeTask::Expression(&f.body)];
        while let Some(task) = tasks.pop() {
            spend(&mut remaining)?;
            match task {
                ScopeTask::Bind(name) => { *scope.entry(name).or_default() += 1; }
                ScopeTask::Unbind(name) => {
                    let count = scope.get_mut(name).ok_or("function dependency scope imbalance")?;
                    *count -= 1;
                    if *count == 0 { scope.remove(name); }
                }
                ScopeTask::Expression(e) => {
                    match e {
                        Expr::Let(name, annotation, initial, body) => {
                            if let Some(t) = annotation { types.push(TypeTask::Type(t)); }
                            tasks.extend([ScopeTask::Unbind(name), ScopeTask::Expression(body),
                                          ScopeTask::Bind(name), ScopeTask::Expression(initial)]);
                            continue;
                        }
                        Expr::Lambda(name, body) => {
                            tasks.extend([ScopeTask::Unbind(name), ScopeTask::Expression(body), ScopeTask::Bind(name)]);
                            continue;
                        }
                        Expr::Call(name, _) => {
                            if let Some(callee) = index.get(name.as_str()) {
                                if scheduled.insert(callee.name.as_str()) { pending.push(*callee); }
                            }
                        }
                        Expr::Record(name, _) => types.push(TypeTask::Name(name)),
                        Expr::Field(base, _) => {
                            if let Expr::Var(name) = base.as_ref() {
                                if !scope.contains_key(name.as_str()) && p.enums.contains_key(name) {
                                    types.push(TypeTask::Name(name));
                                }
                            }
                        }
                        _ => {}
                    }
                    tasks.extend(children(e).into_iter().rev().map(ScopeTask::Expression));
                }
            }
        }
    }
    while let Some(task) = types.pop() {
        spend(&mut remaining)?;
        match task {
            TypeTask::Type(t) => match t {
                Type::Named(name) => types.push(TypeTask::Name(name)),
                Type::List(t) | Type::Buffer(t) | Type::Option(t) | Type::Vector(t, _) => types.push(TypeTask::Type(t)),
                Type::Map(a, b) | Type::Result(a, b) | Type::Table(a, b) => {
                    types.extend([TypeTask::Type(a), TypeTask::Type(b)]);
                }
                Type::Unknown => return Err("unresolved type in function dependency analysis".into()),
                _ => {}
            },
            TypeTask::Name(name) => {
                if !result.named_types.insert(name.to_owned()) { continue; }
                if let Some(fields) = p.records.get(name) {
                    types.extend(fields.iter().map(|(_, t)| TypeTask::Type(t)));
                } else if !p.enums.contains_key(name) && !ids.contains(name) {
                    return Err(format!("unknown named type in function dependencies: {name}"));
                }
            }
        }
    }
    Ok(result)
}

enum FreeTask<'a> {
    Visit(&'a Expr),
    Enter(&'a str),
    Exit,
}

/// Iterative lexical traversal. A binding chain can reuse the traversal
/// stacks for all its initializers. No symbol or result outlives a visit.
#[derive(Default)]
pub(crate) struct FreeVisitor<'a> {
    pending: Vec<FreeTask<'a>>,
    bound: Vec<&'a str>,
}

impl<'a> FreeVisitor<'a> {
    pub fn visit(&mut self, e: &'a Expr, mut visit: impl FnMut(&'a str)) {
        use FreeTask::*;
        let Self { pending, bound } = self;
        pending.clear();
        bound.clear();
        pending.push(Visit(e));
        while let Some(task) = pending.pop() {
            match task {
                Enter(name) => bound.push(name),
                Exit => { bound.pop(); }
                Visit(Expr::Var(n)) => {
                    if !bound.contains(&n.as_str()) { visit(n); }
                }
                Visit(Expr::Let(name, _, initializer, body)) => {
                    // Bind only after the initializer has read the outer value.
                    pending.extend([Exit, Visit(body), Enter(name), Visit(initializer)]);
                }
                Visit(Expr::Lambda(name, body)) => pending.extend([Exit, Visit(body), Enter(name)]),
                // Schedule direct children in reverse source order on the
                // existing work stack. No temporary child vectors are needed.
                Visit(Expr::Binary(_, a, b)) => pending.extend([Visit(b), Visit(a)]),
                Visit(Expr::Field(x, _) | Expr::Neg(x) | Expr::Try(x)) => pending.push(Visit(x)),
                Visit(Expr::Call(_, args)) => pending.extend(args.iter().rev().map(Visit)),
                Visit(Expr::Method(receiver, _, args)) => {
                    pending.extend(args.iter().rev().map(Visit));
                    pending.push(Visit(receiver));
                }
                Visit(Expr::Record(_, fields)) => {
                    pending.extend(fields.iter().rev().map(|(_, e)| Visit(e)));
                }
                Visit(Expr::Num(_) | Expr::Float(_) | Expr::Double(_) | Expr::Bool(_)
                    | Expr::String(_) | Expr::Unit) => {}
            }
        }
    }
}

pub(crate) fn visit_free<'a>(e: &'a Expr, visit: impl FnMut(&'a str)) {
    FreeVisitor::default().visit(e, visit);
}

pub fn free_variables(e: &Expr) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    visit_free(e, |n| {
        if !out.contains(n) {
            out.insert(n.to_owned());
        }
    });
    out
}

pub fn references_free(e: &Expr, name: &str) -> bool {
    free_variables(e).contains(name)
}

/// Fresh substitution targets must avoid bound names as well as free uses.
/// Renaming a free variable to an existing binder would otherwise capture it.
pub fn mentions_variable(e: &Expr, name: &str) -> bool {
    let mut found=false;
    walk(e,|e|if matches!(e,Expr::Var(n)|Expr::Lambda(n,_)|Expr::Let(n,_,_,_) if n==name){found=true});
    found
}

/// Names that a fresh source binding must avoid, including unexpanded contract
/// bodies and lexical binders. This grants no semantic or rewrite authority.
pub(crate) fn program_names(p: &Program) -> BTreeSet<String> {
    fn expression(e: &Expr, names: &mut BTreeSet<String>) {
        crate::analysis::walk(e, |e| {
            if let Expr::Var(n) | Expr::Call(n, _) | Expr::Lambda(n, _) | Expr::Let(n, _, _, _) = e
            {
                names.insert(n.clone());
            }
        });
    }
    fn block(body: &[Statement], names: &mut BTreeSet<String>) {
        let mut pending = body.iter().collect::<Vec<_>>();
        while let Some(s) = pending.pop() {
            match s {
                Statement::Let(n, _, e) => {
                    names.insert(n.clone());
                    expression(e, names);
                }
                Statement::Return(e) | Statement::Emit(_, e) | Statement::Expr(e) => {
                    expression(e, names)
                }
                Statement::If(e, a, b) => {
                    expression(e, names);
                    pending.extend(a);
                    pending.extend(b);
                }
            }
        }
    }
    let mut names = p
        .ids
        .iter()
        .chain(p.records.keys())
        .chain(p.enums.keys())
        .chain(p.events.keys())
        .cloned()
        .collect::<BTreeSet<_>>();
    for d in p.states.iter().chain(&p.keeps) {
        names.insert(d.name.clone());
        expression(&d.value, &mut names);
    }
    for f in &p.functions {
        names.insert(f.name.clone());
        names.extend(f.params.iter().map(|(n, _)| n.clone()));
        expression(&f.body, &mut names);
    }
    for a in &p.actions {
        names.insert(a.name.clone());
        names.extend(a.params.iter().map(|(n, _)| n.clone()));
        block(&a.body, &mut names);
    }
    for s in &p.contracts.specifications {
        names.insert(s.name.clone());
        names.extend(s.params.iter().map(|(n, _)| n.clone()));
        for e in s.requires.iter().chain(&s.ensures) {
            expression(e, &mut names);
        }
    }
    for i in &p.contracts.implementations {
        names.insert(i.name.clone());
        names.insert(i.specification.clone());
        block(&i.body, &mut names);
    }
    for e in &p.contracts.invariants {
        expression(e, &mut names);
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_walk_keeps_child_order_and_fails_closed_at_the_exact_limit() {
        let call = Expr::Call("f".into(), vec![Expr::Num(1), Expr::Num(2)]);
        let tree = Expr::Method(
            Box::new(call),
            "map".into(),
            vec![
                Expr::Lambda("v".into(), Box::new(Expr::Num(3))),
                Expr::Record("R".into(), vec![("x".into(), Expr::Num(4)), ("y".into(), Expr::Num(5))]),
            ],
        );
        let mut order = Vec::new();
        walk(&tree, |e| {
            if let Expr::Num(n) = e { order.push(*n); }
        });
        assert_eq!(order, [1, 2, 3, 4, 5]);
        assert_eq!(node_count(&tree, 9), Some(9));
        assert_eq!(node_count(&tree, 8), None);
        let mut visited = 0;
        assert_eq!(walk_bounded(&tree, 0, |_| visited += 1), None);
        assert_eq!(visited, 0);
        assert_eq!(walk_bounded(&tree, 8, |_| visited += 1), None);
        assert_eq!(visited, 8);
    }

    #[test]
    fn contextual_walk_retains_variant_callback_and_constructor_types() {
        let checked = crate::core::CheckedModule::from_source(crate::syntax::parse(
            "module walk;fn mapped(x:Result<u32,Bool>)->Result<u32,Bool>{return x.map(fn(v)=>v+1);} fn errors(x:Result<u32,Bool>)->Result<u32,Bool>{return x.map_err(fn(v)=>v);} fn fold(x:Result<u32,Bool>)->u32{return x.fold(fn(v)=>v,fn(b)=>0);} fn optional(x:Option<u32>)->Option<u32>{return x.map(fn(v)=>v+1);} fn typed()->Result<u32,Bool>{return Ok(0);}",
        ).unwrap()).unwrap();
        let p=checked.program();
        let mut numbers=Vec::new();
        for f in &p.functions {
            typed_walk_context(p,f,|e,env,want| {
                if matches!(e,Expr::Num(_)) {
                    numbers.push(crate::check::infer_context(e,env,p,want).unwrap());
                }
            }).unwrap();
        }
        assert!(!numbers.is_empty());
        assert!(numbers.iter().all(|t| *t==Type::U32));
    }
    #[test]
    fn shadowing_applies_to_body_but_not_initializer() {
        let v = |n: &str| Box::new(Expr::Var(n.into()));
        let e = Expr::Let(
            "a".into(),
            None,
            v("a"),
            Box::new(Expr::Lambda("a".into(), v("a"))),
        );
        assert_eq!(free_variables(&e), BTreeSet::from(["a".into()]));
        assert_eq!(node_count(&e, 4), Some(4));
        assert_eq!(node_count(&e, 3), None);
        let e = Expr::Lambda("a".into(), Box::new(e));
        assert!(free_variables(&e).is_empty());
    }
    #[test]
    fn captures_under_try_record_and_method_are_seen() {
        let e = Expr::Try(Box::new(Expr::Record(
            "R".into(),
            vec![(
                "x".into(),
                Expr::Method(
                    Box::new(Expr::Var("xs".into())),
                    "map".into(),
                    vec![Expr::Lambda(
                        "x".into(),
                        Box::new(Expr::Var("capture".into())),
                    )],
                ),
            )],
        )));
        assert_eq!(
            free_variables(&e),
            BTreeSet::from(["xs".into(), "capture".into()])
        );
    }
}

/// Stable source paths paired with this expression tree's borrowed node addresses.
pub fn paths(e: &Expr) -> std::collections::BTreeMap<usize, Vec<usize>> {
    let mut result = std::collections::BTreeMap::new();
    let mut pending = vec![(e, vec![])];
    while let Some((e, path)) = pending.pop() {
        result.insert(e as *const Expr as usize, path.clone());
        for (i, child) in children(e).into_iter().enumerate() {
            let mut p = path.clone();
            p.push(i);
            pending.push((child, p));
        }
    }
    result
}

/// Visit checked pure source with lexical types, including fixed callback scopes.
/// This exposes admissible places; it neither chooses borrowing nor grants a
/// rewrite. Unknown callback scopes are skipped. Resource exhaustion is an error.
pub fn typed_walk(
    program: &crate::core::Program,
    function: &crate::core::Function,
    mut visit: impl FnMut(&Expr, &crate::check::Env),
) -> crate::LangResult<()> {
    typed_walk_context(program,function,|expression,env,_|visit(expression,env))
}

/// Expected value arguments of fixed collection methods. Callback binders are
/// handled by their own scopes; this transports existing type judgments only.
pub(crate) fn collection_argument_context(receiver:&Type,method:&str,index:usize)->Option<Type> {
    match (receiver,method,index) {
        (Type::List(_),"concat",0)=>Some(receiver.clone()),
        (Type::Buffer(t),"push",0)
        |(Type::Buffer(t),"set",1)
        |(Type::List(t)|Type::Buffer(t),"at_or",1)
        |(Type::Buffer(t),"fill_range",2)=>Some(*t.clone()),
        (Type::List(_)|Type::Buffer(_),"at_or",0)
        |(Type::Buffer(_),"set",0)
        |(Type::Buffer(_),"swap"|"fill_range"|"copy_within",_)=>Some(Type::U32),
        (Type::Map(k,_),"set"|"get_or"|"contains"|"remove",0)=>Some(*k.clone()),
        (Type::Map(_,v),"set"|"get_or",1)=>Some(*v.clone()),
        _=>None,
    }
}
/// Preserve the expected type when exposing lexical source judgments. Consumers
/// must not reinterpret contextually typed literals with an unrelated default.
pub fn typed_walk_context(
    program: &crate::core::Program,
    function: &crate::core::Function,
    mut visit: impl FnMut(&Expr, &crate::check::Env, Option<&crate::core::Type>),
) -> crate::LangResult<()> {
    use crate::core::Type;
    type Pending<'a> = (&'a Expr, crate::check::Env, Option<Type>, usize);
    fn callback<'a>(
        expression: &'a Expr,
        parameters: &[Type],
        result: Option<Type>,
        env: &crate::check::Env,
        depth: usize,
        pending: &mut Vec<Pending<'a>>,
    ) {
        let mut body = expression;
        let mut local = env.clone();
        let mut depth = depth;
        for ty in parameters {
            let Expr::Lambda(name, nested) = body else {
                pending.push((body, local, None, depth));
                return;
            };
            local.insert(name.clone(), ty.clone());
            body = nested;
            depth += 1;
        }
        pending.push((body, local, result, depth));
    }
    let mut pending = vec![(
        &function.body,
        crate::check::params_env(&function.params)?,
        Some(function.result.clone()),
        0usize,
    )];
    let mut nodes = 0usize;
    while let Some((e, env, want, depth)) = pending.pop() {
        nodes += 1;
        if nodes > 1_000_000 || depth > crate::nesting::limit(256) {
            return Err("typed source walk limit".into());
        }
        visit(e, &env, want.as_ref());
        match e {
            Expr::Let(name, annotation, initial, body) => {
                let ty =
                    crate::check::infer_context(initial, &env, program, annotation.as_deref())?;
                let mut local = env.clone();
                local.insert(name.clone(), ty.clone());
                pending.push((body, local, want, depth + 1));
                pending.push((initial, env, Some(ty), depth + 1));
            }
            Expr::Record(name, fields) => {
                for (field, value) in fields {
                    let ty = program
                        .records
                        .get(name)
                        .and_then(|fs| fs.iter().find(|(n, _)| n == field))
                        .map(|(_, t)| t.clone());
                    pending.push((value, env.clone(), ty, depth + 1));
                }
            }
            Expr::Call(name, args)
                if ["foldr", "foldl", "fold_until"].contains(&name.as_str())
                    && args.len() == if name == "fold_until" { 4 } else { 3 } =>
            {
                let result = crate::check::infer_context(e, &env, program, want.as_ref())?;
                let Type::List(item) = crate::check::infer(&args[0], &env, program)? else {
                    return Err("typed fold receiver".into());
                };
                let parameters = [*item, result.clone()];
                for (i, arg) in args.iter().enumerate().skip(2) {
                    callback(
                        arg,
                        &parameters,
                        Some(if name == "fold_until" && i == 2 {
                            Type::Bool
                        } else {
                            result.clone()
                        }),
                        &env,
                        depth + 1,
                        &mut pending,
                    );
                }
                pending.push((&args[1], env.clone(), Some(result), depth + 1));
                pending.push((&args[0], env, None, depth + 1));
            }
            Expr::Method(receiver,name,args) if ["fold","map","map_err"].contains(&name.as_str())
                && matches!(crate::check::infer(receiver,&env,program)?,Type::Option(_)|Type::Result(..)) => {
                let input=crate::check::infer(receiver,&env,program)?;
                let result=crate::check::infer_context(e,&env,program,want.as_ref())?;
                if name=="fold" {
                    let parameters=match input {Type::Option(t)=>vec![*t,Type::Unit],Type::Result(a,b)=>vec![*a,*b],_=>unreachable!()};
                    for (arg,parameter) in args.iter().zip(parameters){callback(arg,&[parameter],Some(result.clone()),&env,depth+1,&mut pending);}
                } else {
                    let (parameter,output)=match (input,result,name.as_str()) {
                        (Type::Option(a),Type::Option(b),"map")=>(*a,*b),
                        (Type::Result(a,_),Type::Result(b,_),"map")=>(*a,*b),
                        (Type::Result(_,a),Type::Result(_,b),"map_err")=>(*a,*b),
                        _=>return Err("typed variant callback".into()),
                    };
                    callback(&args[0],&[parameter],Some(output),&env,depth+1,&mut pending);
                }
                pending.push((receiver,env,None,depth+1));
            }
            Expr::Call(name,args) if ["repeat","repeat_until"].contains(&name.as_str()) => {
                let result=crate::check::infer_context(e,&env,program,want.as_ref())?;
                let step=if name=="repeat" {2}else{3};
                callback(&args[step],&[Type::U32,result.clone()],Some(result.clone()),&env,depth+1,&mut pending);
                if step==3 {callback(&args[2],&[result.clone()],Some(Type::Bool),&env,depth+1,&mut pending);}
                pending.push((&args[1],env.clone(),Some(result),depth+1));
                pending.push((&args[0],env,Some(Type::U32),depth+1));
            }
            Expr::Call(name,args) if name=="parallel_map" && args.len()==3 => {
                let Type::List(input)=crate::check::infer(&args[0],&env,program)? else{return Err("typed parallel receiver".into())};
                let Type::List(output)=crate::check::infer_context(e,&env,program,want.as_ref())? else{return Err("typed parallel result".into())};
                callback(&args[2],&[Type::U32,*input],Some(*output),&env,depth+1,&mut pending);
                pending.push((&args[1],env.clone(),Some(Type::U32),depth+1));pending.push((&args[0],env,None,depth+1));
            }
            Expr::Method(receiver,name,args) if name=="borrow_range" && args.len()==3 => {
                let input=crate::check::infer(receiver,&env,program)?;
                if !matches!(input,Type::Buffer(_)){return Err("typed borrowed receiver".into())}
                let result=crate::check::infer_context(e,&env,program,want.as_ref())?;
                callback(&args[2],&[input],Some(result),&env,depth+1,&mut pending);
                pending.push((&args[1],env.clone(),Some(Type::U32),depth+1));
                pending.push((&args[0],env.clone(),Some(Type::U32),depth+1));
                pending.push((receiver,env,None,depth+1));
            }
            Expr::Method(receiver,name,args) if name=="split_at" && args.len()==2 => {
                let input=crate::check::infer(receiver,&env,program)?;
                if !matches!(input,Type::Buffer(_)){return Err("typed split receiver".into())}
                callback(&args[1],&[input.clone(),input.clone()],Some(input),&env,depth+1,&mut pending);
                pending.push((&args[0],env.clone(),Some(Type::U32),depth+1));pending.push((receiver,env,None,depth+1));
            }
            Expr::Method(receiver,name,args) if name=="map_parallel" && args.len()==2 => {
                let input=crate::check::infer(receiver,&env,program)?;
                let item=match input{Type::List(t)|Type::Buffer(t)=>*t,_=>return Err("typed parallel receiver".into())};
                let result=crate::check::infer_context(e,&env,program,want.as_ref())?;
                let output=match result{Type::List(t)|Type::Buffer(t)=>*t,_=>return Err("typed parallel result".into())};
                callback(&args[1],&[Type::U32,item],Some(output),&env,depth+1,&mut pending);
                pending.push((&args[0],env.clone(),Some(Type::U32),depth+1));pending.push((receiver,env,None,depth+1));
            }
            Expr::Call(name,args) if ["Ok","Err","Some"].contains(&name.as_str()) && args.len()==1 => {
                let result=crate::check::infer_context(e,&env,program,want.as_ref())?;
                let child=match (name.as_str(),result) {
                    ("Some",Type::Option(a))|("Ok",Type::Result(a,_))=>*a,
                    ("Err",Type::Result(_,b))=>*b,
                    _=>return Err("typed constructor correspondence".into()),
                };
                pending.push((&args[0],env,Some(child),depth+1));
            }
            Expr::Method(receiver, name, args)
                if ["map", "filter", "map_indexed", "zip"].contains(&name.as_str())
                    && args.len() == if name == "zip" { 2 } else { 1 } =>
            {
                let context = crate::check::method_receiver_context(name, want.as_ref());
                let input = crate::check::infer_context(receiver, &env, program, context)?;
                let item = match input {
                    Type::List(t) | Type::Vector(t, _) | Type::Buffer(t) => *t,
                    _ => return Err("typed sequence receiver".into()),
                };
                let result = crate::check::infer_context(e, &env, program, want.as_ref())?;
                let output = match result {
                    Type::List(t) | Type::Vector(t, _) | Type::Buffer(t) => Some(*t),
                    _ => None,
                };
                if name == "zip" {
                    let Type::List(other) = crate::check::infer(&args[0], &env, program)? else {
                        return Err("typed zip receiver".into());
                    };
                    callback(
                        &args[1],
                        &[item, *other],
                        output,
                        &env,
                        depth + 1,
                        &mut pending,
                    );
                    pending.push((&args[0], env.clone(), None, depth + 1));
                } else {
                    let parameters = if name == "map_indexed" {
                        vec![Type::U32, item]
                    } else {
                        vec![item]
                    };
                    callback(
                        &args[0],
                        &parameters,
                        if name == "filter" {
                            Some(Type::Bool)
                        } else {
                            output
                        },
                        &env,
                        depth + 1,
                        &mut pending,
                    );
                }
                pending.push((receiver, env, context.cloned(), depth + 1));
            }
            Expr::Method(receiver,name,args) => {
                let context = crate::check::method_receiver_context(name, want.as_ref());
                let input=crate::check::infer_context(receiver,&env,program,context).ok();
                for (i,arg) in args.iter().enumerate() {
                    pending.push((arg,env.clone(),input.as_ref().and_then(|t|collection_argument_context(t,name,i)),depth+1));
                }
                pending.push((receiver,env,context.cloned(),depth+1));
            }
            Expr::Call(name, args) if name == "list" => {
                let element = match want {
                    Some(Type::List(t)) => Some(*t),
                    _ => None,
                };
                for arg in args {
                    pending.push((arg, env.clone(), element.clone(), depth + 1));
                }
            }
            Expr::Call(name, args) if name == "choose" && args.len() == 3 => {
                pending.push((&args[0], env.clone(), Some(Type::Bool), depth + 1));
                pending.push((&args[1], env.clone(), want.clone(), depth + 1));
                pending.push((&args[2], env, want, depth + 1));
            }
            Expr::Call(name, args) if program.functions.iter().any(|f| &f.name == name) => {
                let callee = program.functions.iter().find(|f| &f.name == name).unwrap();
                for (arg, (_, ty)) in args.iter().zip(&callee.params) {
                    pending.push((arg, env.clone(), Some(ty.clone()), depth + 1));
                }
            }
            Expr::Binary(op, left, right)
                if ["+", "-", "*", "&", "|", "^", "&&", "||"].contains(&op.as_str()) =>
            {
                let ty = crate::check::infer_context(e, &env, program, want.as_ref()).ok();
                pending.push((left, env.clone(), ty.clone(), depth + 1));
                pending.push((right, env, ty, depth + 1));
            }
            Expr::Lambda(_, _) => (),
            _ => {
                for child in children(e) {
                    pending.push((child, env.clone(), None, depth + 1));
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn type_children(ty: &Type, out: &mut BTreeSet<String>) {
    match ty {
        Type::Named(n) => { out.insert(n.clone()); }
        Type::List(t) | Type::Option(t) | Type::Vector(t, _) | Type::Buffer(t) => type_children(t, out),
        Type::Result(a,b) | Type::Table(a,b) | Type::Map(a,b) => { type_children(a,out);type_children(b,out); }
        Type::U64 | Type::U32 | Type::I32 | Type::F32 | Type::F64 | Type::Int
        | Type::Unit | Type::String | Type::Bool | Type::Unknown => (),
    }
}
/// All nominal records on a recursive type path. No representation selection
/// follows from this fact; consumers keep their own ownership/codec checks.
pub fn cyclic_records(p: &Program) -> BTreeSet<String> {
    let edges=p.records.iter().map(|(n,fs)| {
        let mut xs=BTreeSet::new();for (_,t) in fs {type_children(t,&mut xs);}
        (n.clone(),xs)
    }).collect::<BTreeMap<_,_>>();
    edges.keys().filter(|root| {
        let mut pending=edges[*root].iter().cloned().collect::<Vec<_>>();let mut seen=BTreeSet::new();
        while let Some(n)=pending.pop() {
            if &n==*root {return true;}
            if seen.insert(n.clone()) {if let Some(xs)=edges.get(&n) {pending.extend(xs.iter().cloned());}}
        }
        false
    }).cloned().collect()
}

/// Exact strongly connected components of the source function-call graph.
/// Membership describes a cycle; each consumer must check its own capability.
pub fn recursive_function_groups(p: &Program) -> LangResult<Vec<Vec<usize>>> {
    if p.functions.len() > crate::core::MAX_DECLARATIONS { return Err("function graph size limit".into()); }
    let names = p.functions.iter().enumerate().map(|(i, f)| (f.name.as_str(), i)).collect::<BTreeMap<_,_>>();
    let edges = p.functions.iter().map(|f| {
        let mut calls = BTreeSet::new(); crate::check::calls(&f.body, &mut calls);
        calls.iter().filter_map(|name| names.get(name.as_str()).copied()).collect::<Vec<_>>()
    }).collect::<Vec<_>>();
    struct Graph<'a> {
        edges: &'a [Vec<usize>], next: usize, indices: Vec<Option<usize>>,
        low: Vec<usize>, active: Vec<bool>, stack: Vec<usize>, groups: Vec<Vec<usize>>, work: usize,
    }
    impl Graph<'_> {
        fn visit(&mut self, node: usize, depth: usize) -> LangResult<()> {
            if depth > crate::nesting::limit(128) || self.work == 0 { return Err("function graph traversal limit".into()); }
            self.work -= 1;
            let index = self.next; self.next += 1;
            self.indices[node] = Some(index); self.low[node] = index;
            self.active[node] = true; self.stack.push(node);
            // Call edges are immutable; recursion mutates only the SCC state.
            let edges = self.edges;
            for &child in &edges[node] {
                if self.work == 0 { return Err("function graph edge limit".into()); }
                self.work -= 1;
                if self.indices[child].is_none() {
                    self.visit(child, depth + 1)?;
                    self.low[node] = self.low[node].min(self.low[child]);
                } else if self.active[child] {
                    self.low[node] = self.low[node].min(self.indices[child].unwrap());
                }
            }
            if self.low[node] == index {
                let mut group = vec![];
                loop {
                    let child = self.stack.pop().ok_or("function graph stack")?;
                    self.active[child] = false; group.push(child);
                    if child == node { break; }
                }
                if group.len() > 1 || self.edges[node].contains(&node) {
                    group.sort_unstable(); self.groups.push(group);
                }
            }
            Ok(())
        }
    }
    let n = p.functions.len();
    let mut graph = Graph { edges: &edges, next: 0, indices: vec![None;n], low: vec![0;n],
        active: vec![false;n], stack: vec![], groups: vec![], work: 800_000 };
    for node in 0..n { if graph.indices[node].is_none() { graph.visit(node, 0)?; } }
    graph.groups.sort(); Ok(graph.groups)
}
