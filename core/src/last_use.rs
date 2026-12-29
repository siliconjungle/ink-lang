//! Conservative lexical final-use facts for literal ownership lowering.
//! No algebraic rewrite or workload-specific strategy is selected here.
use crate::core::Expr;
use std::collections::{BTreeMap, BTreeSet};

// Names borrow the query's immutable AST/parameters. Entering a lexical scope
// changes only its binder; restore even when a bounded traversal returns None.
type Env<'a> = BTreeMap<&'a str, usize>;
fn with_binding<'a, R>(
    env: &mut Env<'a>, name: &'a str, id: usize,
    visit: impl FnOnce(&mut Env<'a>) -> R,
) -> R {
    let previous = env.insert(name, id);
    let result = visit(env);
    if let Some(previous) = previous {
        env.insert(name, previous);
    } else {
        env.remove(name);
    }
    result
}

/// Sites refer to this borrowed expression tree only; they are never proof IDs.
#[derive(Default)]
pub struct LastUses {
    sites: BTreeSet<usize>,
    fields: BTreeSet<usize>,
}
impl LastUses {
    /// Reuse enclosing lexical facts only for a direct callback that executes
    /// at most once. Repeated or escaping closures must keep captures shared.
    pub fn inherit_once(&mut self, enclosing: &Self) {
        self.sites.extend(&enclosing.sites);
        self.fields.extend(&enclosing.fields);
    }
    pub fn contains(&self, expression: &Expr) -> bool {
        self.sites.contains(&(expression as *const Expr as usize))
    }
    /// A projection is final when no later read overlaps its record path.
    pub fn contains_field(&self, expression: &Expr) -> bool {
        self.fields.contains(&(expression as *const Expr as usize))
    }
}

// One map per lexical owner. Each read is identified by its address in this
// immutable tree. An empty path represents the final root variable use.
// A field read can be final for its path independently of that root use.
type Reads<'a> = BTreeMap<usize, Vec<&'a str>>;
type Live<'a> = BTreeMap<usize, Reads<'a>>;

#[derive(Default)]
struct Walk<'a> {
    next: usize,
    nodes: usize,
    finals: Live<'a>,
    finished: Vec<(usize, Reads<'a>)>,
    captured: BTreeSet<usize>,
}

// A read preceding the split must survive both paths. A read introduced
// in one arm executes only on that path. This applies equally to the root
// variable and every one of its projected fields.
fn merge<'a>(mut left: Live<'a>, right: Live<'a>, before: Live<'a>) -> Live<'a> {
    left.retain(|owner, reads| {
        if let Some(prior) = before.get(owner) {
            let other = right.get(owner);
            reads.retain(|site, _| {
                !prior.contains_key(site) || other.is_some_and(|sites| sites.contains_key(site))
            });
        }
        !reads.is_empty()
    });
    for (owner, mut reads) in right {
        if let Some(prior) = before.get(&owner) {
            reads.retain(|site, _| !prior.contains_key(site));
        }
        if !reads.is_empty() {
            left.entry(owner).or_default().extend(reads);
        }
    }
    left
}

impl<'a> Walk<'a> {
    fn binding(
        &mut self,
        name: &'a str,
        body: &'a Expr,
        env: &mut Env<'a>,
        depth: usize,
    ) -> Option<()> {
        let id = self.next;
        self.next += 1;
        with_binding(env, name, id, |env| self.visit(body, env, depth + 1))?;
        if let Some(reads) = self.finals.remove(&id) {
            self.finished.push((id, reads));
        }
        Some(())
    }
    fn synchronous(
        &mut self,
        receiver: Option<&'a Expr>,
        args: &'a [Expr],
        env: &mut Env<'a>,
        depth: usize,
    ) -> Option<()> {
        let before = self.captured.clone();
        if let Some(receiver) = receiver {
            self.visit(receiver, env, depth + 1)?;
        }
        for arg in args {
            self.visit(arg, env, depth + 1)?;
        }
        // Direct callbacks release their loans on return. Earlier unknown
        // captures remain shared throughout the containing scope.
        let captures = &self.captured;
        self.finals
            .retain(|id, _| before.contains(id) || !captures.contains(id));
        self.captured = before;
        Some(())
    }
    fn branches(
        &mut self,
        branches: &'a [Expr],
        bind: bool,
        env: &mut Env<'a>,
        depth: usize,
    ) -> Option<()> {
        let before = self.finals.clone();
        let mut arm = |w: &mut Self, e: &'a Expr| {
            if bind {
                let Expr::Lambda(name, body) = e else {
                    return None;
                };
                w.binding(name, body, env, depth)
            } else {
                w.visit(e, env, depth + 1)
            }
        };
        arm(self, &branches[0])?;
        let left = std::mem::replace(&mut self.finals, before.clone());
        arm(self, &branches[1])?;
        let right = std::mem::take(&mut self.finals);
        self.finals = merge(left, right, before);
        Some(())
    }
    fn visit(&mut self, e: &'a Expr, env: &mut Env<'a>, depth: usize) -> Option<()> {
        self.nodes += 1;
        let limit = crate::nesting::limit(256);
        if depth > limit || self.nodes > 1_000_000 {
            return None;
        }
        if matches!(e, Expr::Field(..) | Expr::Var(..)) {
            let mut base = e;
            let mut path = Vec::new();
            while let Expr::Field(parent, field) = base {
                path.push(field.as_str());
                if depth + path.len() > limit {
                    return None;
                }
                base = parent.as_ref();
            }
            if let Expr::Var(name) = base {
                // Count every node in a chain even though both kinds of
                // final use can be computed in a single visit.
                self.nodes += path.len();
                if self.nodes > 1_000_000 {
                    return None;
                }
                if let Some(id) = env.get(name.as_str()) {
                    let reads = self.finals.entry(*id).or_default();
                    if path.is_empty() {
                        reads.clear();
                    } else {
                        path.reverse();
                        reads.retain(|_, old| !(old.starts_with(&path) || path.starts_with(old)));
                        reads.insert(e as *const Expr as usize, path);
                    }
                    reads.insert(base as *const Expr as usize, Vec::new());
                }
                return Some(());
            }
            // A projection of a computed value has no lexical owner. Visit
            // the computation once without rescanning every shorter prefix.
            let fields = path.len();
            self.nodes += fields - 1; // visit counts the base itself
            return self.visit(base, env, depth + fields);
        }
        match e {
            Expr::Let(name, _, value, body) => {
                self.visit(value, env, depth + 1)?;
                self.binding(name, body, env, depth)?;
            }
            Expr::Lambda(name, body) => {
                for free in crate::analysis::free_variables(e) {
                    if let Some(id) = env.get(free.as_str()) {
                        self.captured.insert(*id);
                    }
                }
                self.binding(name, body, env, depth)?;
            }
            Expr::Call(name, args) if finite_callbacks(name, args).is_some() => {
                self.synchronous(None, args, env, depth)?;
            }
            Expr::Call(name, args) if name == "choose" && args.len() == 3 => {
                self.visit(&args[0], env, depth + 1)?;
                self.branches(&args[1..], false, env, depth)?;
            }
            Expr::Method(receiver, name, args)
                if name == "fold"
                    && args.len() == 2
                    && args.iter().all(|arg| matches!(arg, Expr::Lambda(..))) =>
            {
                // A variant fold runs exactly one of its direct callbacks.
                self.visit(receiver, env, depth + 1)?;
                self.branches(args, true, env, depth)?;
            }
            Expr::Method(receiver, name, args) if finite_method_callbacks(name, args).is_some() => {
                self.synchronous(Some(receiver), args, env, depth)?;
            }
            // Preserve eager liveness for short-circuit operands.
            _ => {
                for child in crate::analysis::children(e) {
                    self.visit(child, env, depth + 1)?;
                }
            }
        }
        Some(())
    }
}

/// Captured bindings remain shared inside callbacks, which may run repeatedly.
/// Direct callbacks of fixed synchronous loops/methods end their loans on return.
/// Shadowing uses fresh binding identities. Exhausted budgets retain copying.
pub fn analyse<'a>(body: &'a Expr, parameters: impl IntoIterator<Item = &'a str>) -> LastUses {
    let mut env: Env<'_> = parameters
        .into_iter()
        .enumerate()
        .map(|(id, name)| (name, id))
        .collect();
    let mut walk = Walk {
        next: env.len(),
        ..Default::default()
    };
    let mut result = LastUses::default();
    if walk.visit(body, &mut env, 0).is_none() {
        return result;
    }
    for (id, reads) in walk.finished.into_iter().chain(walk.finals) {
        if walk.captured.contains(&id) {
            continue;
        }
        for (site, path) in reads {
            if path.is_empty() {
                result.sites.insert(site);
            } else {
                result.fields.insert(site);
            }
        }
    }
    result
}

// These fixed primitives execute their direct callbacks synchronously and do
// not return closures. Unknown calls/lambdas keep the conservative lifetime.
fn finite_callbacks(name:&str,args:&[Expr])->Option<&'static [usize]>{
    let slots:&'static [usize]=match (name,args.len()){
        ("repeat",3)|("foldl",3)|("foldr",3)|("parallel_map",3)=>&[2],
        ("repeat_until",4)|("fold_until",4)=>&[2,3],
        _=>return None,
    };
    slots.iter().all(|index|matches!(args[*index],Expr::Lambda(..))).then_some(slots)
}

// Checked collection/variant methods also join their direct callbacks before
// returning first-order values. Variant fold retains its distinct branch facts.
fn finite_method_callbacks(name:&str,args:&[Expr])->Option<&'static [usize]>{
    let slots:&'static [usize]=match (name,args.len()){
        ("map"|"map_indexed"|"filter"|"map_err",1)=>&[0],
        ("zip"|"map_parallel",2)=>&[1],
        _=>return None,
    };
    slots.iter().all(|index|matches!(args[*index],Expr::Lambda(..))).then_some(slots)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn v(n: &str) -> Expr {
        Expr::Var(n.into())
    }
    #[test]
    fn eager_arguments_and_shadowing() {
        let e = Expr::Let(
            "xs".into(),
            None,
            Box::new(v("xs")),
            Box::new(Expr::Call("pair".into(), vec![v("xs"), v("xs")])),
        );
        let facts = analyse(&e, ["xs"]);
        let Expr::Let(_, _, a, b) = &e else {
            unreachable!()
        };
        let Expr::Call(_, args) = b.as_ref() else {
            unreachable!()
        };
        assert!(facts.contains(a));
        assert!(!facts.contains(&args[0]));
        assert!(facts.contains(&args[1]));
    }
    #[test]
    fn repeated_callback_captures_never_move() {
        let e = Expr::Call(
            "pair".into(),
            vec![
                Expr::Lambda(
                    "i".into(),
                    Box::new(Expr::Call("get".into(), vec![v("xs"), v("i")])),
                ),
                v("xs"),
            ],
        );
        let facts = analyse(&e, ["xs"]);
        let Expr::Call(_, args) = &e else {
            unreachable!()
        };
        assert!(!facts.contains(&args[1]));
        let Expr::Lambda(_, b) = &args[0] else {
            unreachable!()
        };
        let Expr::Call(_, args) = b.as_ref() else {
            unreachable!()
        };
        assert!(!facts.contains(&args[0]));
        assert!(facts.contains(&args[1]));
    }
    #[test]
    fn mutually_exclusive_arms_can_each_have_a_final_use_and_depth_fails_closed() {
        let e = Expr::Call("choose".into(), vec![Expr::Bool(true), v("xs"), v("xs")]);
        let f = analyse(&e, ["xs"]);
        let Expr::Call(_, a) = &e else { unreachable!() };
        assert!(f.contains(&a[1]));
        assert!(f.contains(&a[2]));
        let mut deep = v("xs");
        for _ in 0..257 {
            deep = Expr::Neg(Box::new(deep));
        }
        assert!(analyse(&deep, ["xs"]).sites.is_empty());
    }
    #[test]
    fn condition_use_and_later_eager_use_are_not_final() {
        let branch=Expr::Call("choose".into(),vec![v("xs"),v("xs"),Expr::Unit]);
        let facts=analyse(&branch,["xs"]);
        let Expr::Call(_,a)=&branch else{unreachable!()};
        assert!(!facts.contains(&a[0]));assert!(facts.contains(&a[1]));
        let expression=Expr::Call("pair".into(),vec![branch,v("xs")]);
        let facts=analyse(&expression,["xs"]);
        let Expr::Call(_,a)=&expression else{unreachable!()};
        let Expr::Call(_,arms)=&a[0]else{unreachable!()};
        assert!(!facts.contains(&arms[0]));assert!(!facts.contains(&arms[1]));
        assert!(facts.contains(&a[1]));
    }
    #[test]
    fn nested_arms_merge_without_losing_lexical_shadowing() {
        let inner=Expr::Call("choose".into(),vec![Expr::Bool(true),v("xs"),v("xs")]);
        let e=Expr::Call("choose".into(),vec![Expr::Bool(false),inner,
            Expr::Let("xs".into(),None,Box::new(Expr::Unit),Box::new(v("xs")))]);
        let facts=analyse(&e,["xs"]);
        let Expr::Call(_,arms)=&e else{unreachable!()};
        let Expr::Call(_,nested)=&arms[1]else{unreachable!()};
        assert!(facts.contains(&nested[1]));assert!(facts.contains(&nested[2]));
        let Expr::Let(_,_,_,local)=&arms[2]else{unreachable!()};
        assert!(facts.contains(local));
    }
    fn field(root:&str,name:&str)->Expr{Expr::Field(Box::new(v(root)),name.into())}
    #[test]
    fn independent_final_fields_and_later_whole_record_reads(){
        let e=Expr::Record("Pair".into(),vec![("a".into(),field("r","a")),("b".into(),field("r","b"))]);
        let facts=analyse(&e,["r"]);let Expr::Record(_,fs)=&e else{unreachable!()};
        assert!(facts.contains_field(&fs[0].1));assert!(facts.contains_field(&fs[1].1));
        let e=Expr::Call("pair".into(),vec![field("r","a"),v("r")]);
        let facts=analyse(&e,["r"]);let Expr::Call(_,args)=&e else{unreachable!()};
        assert!(!facts.contains_field(&args[0]));
    }
    #[test]
    fn ancestor_descendant_and_repeated_fields_overlap(){
        let nested=Expr::Field(Box::new(field("r","a")),"b".into());
        let e=Expr::Call("pair".into(),vec![field("r","a"),nested,field("r","c")]);
        let facts=analyse(&e,["r"]);let Expr::Call(_,args)=&e else{unreachable!()};
        assert!(!facts.contains_field(&args[0]));assert!(facts.contains_field(&args[1]));assert!(facts.contains_field(&args[2]));
        let e=Expr::Call("pair".into(),vec![field("r","a"),field("r","a")]);
        let facts=analyse(&e,["r"]);let Expr::Call(_,args)=&e else{unreachable!()};
        assert!(!facts.contains_field(&args[0]));assert!(facts.contains_field(&args[1]));
    }
    #[test]
    fn conditional_whole_read_blocks_prior_field_and_later_sibling_is_independent(){
        let e=Expr::Call("pair".into(),vec![field("r","a"),Expr::Call("choose".into(),vec![Expr::Bool(true),v("r"),field("r","b")])]);
        let facts=analyse(&e,["r"]);let Expr::Call(_,args)=&e else{unreachable!()};
        assert!(!facts.contains_field(&args[0]));
        let e=Expr::Call("pair".into(),vec![Expr::Call("choose".into(),vec![Expr::Bool(true),field("r","a"),field("r","a")]),field("r","b")]);
        let facts=analyse(&e,["r"]);let Expr::Call(_,args)=&e else{unreachable!()};let Expr::Call(_,arms)=&args[0] else{unreachable!()};
        assert!(facts.contains_field(&arms[1]));assert!(facts.contains_field(&arms[2]));assert!(facts.contains_field(&args[1]));
    }
    #[test]
    fn captured_field_stays_shared_and_shadowed_field_can_move(){
        let e=Expr::Call("pair".into(),vec![Expr::Lambda("i".into(),Box::new(field("r","a"))),field("r","b")]);
        let facts=analyse(&e,["r"]);let Expr::Call(_,args)=&e else{unreachable!()};let Expr::Lambda(_,body)=&args[0] else{unreachable!()};
        assert!(!facts.contains_field(body));assert!(!facts.contains_field(&args[1]));
        let e=Expr::Let("r".into(),None,Box::new(field("r","a")),Box::new(field("r","b")));
        let facts=analyse(&e,["r"]);let Expr::Let(_,_,a,b)=&e else{unreachable!()};
        assert!(facts.contains_field(a));assert!(facts.contains_field(b));
    }
    #[test]
    fn shadowed_scopes_restore_outer_bindings_before_eager_siblings() {
        let scopes = [
            Expr::Let("r".into(), None, Box::new(Expr::Unit), Box::new(field("r", "a"))),
            Expr::Call("repeat".into(), vec![Expr::Num(1), Expr::Num(0),
                Expr::Lambda("r".into(), Box::new(Expr::Lambda("acc".into(),
                    Box::new(field("r", "a")))))]),
            Expr::Method(Box::new(v("result")), "fold".into(), vec![
                Expr::Lambda("r".into(), Box::new(field("r", "a"))),
                Expr::Lambda("r".into(), Box::new(field("r", "a")))]),
        ];
        for scope in scopes {
            // The first and final reads share the outer identity. A local
            // binder in any eager sibling must neither kill nor replace it.
            for read in [field("r", "a"), v("r")] {
                let e = Expr::Call("pair".into(), vec![read.clone(), scope.clone(), read]);
                let facts = analyse(&e, ["r", "result"]);
                let Expr::Call(_, args) = &e else { unreachable!() };
                assert!(!facts.contains(&args[0]));
                assert!(!facts.contains_field(&args[0]));
                assert!(facts.contains(&args[2]) || facts.contains_field(&args[2]));
            }
        }
    }
    fn loop_read(root:&str)->Expr{
        Expr::Call("repeat".into(),vec![Expr::Num(3),Expr::Num(0),
            Expr::Lambda("i".into(),Box::new(Expr::Lambda("acc".into(),Box::new(field(root,"a")))) )])
    }
    #[test]
    fn synchronous_callback_captures_end_before_later_field_and_whole_moves(){
        for tail in [field("r","a"),v("r")]{
            let e=Expr::Let("result".into(),None,Box::new(loop_read("r")),Box::new(tail));
            let facts=analyse(&e,["r"]);let Expr::Let(_,_,call,tail)=&e else{unreachable!()};
            let Expr::Call(_,args)=call.as_ref()else{unreachable!()};
            let Expr::Lambda(_,inner)=&args[2]else{unreachable!()};let Expr::Lambda(_,body)=inner.as_ref()else{unreachable!()};
            assert!(!facts.contains_field(body));
            assert!(facts.contains_field(tail)||facts.contains(tail));
        }
    }
    #[test]
    fn initial_reads_and_nested_capture_sites_stay_shared(){
        let nested=Expr::Call("repeat".into(),vec![Expr::Num(2),field("r","a"),
            Expr::Lambda("i".into(),Box::new(Expr::Lambda("acc".into(),Box::new(loop_read("r")))))]);
        let e=Expr::Let("result".into(),None,Box::new(nested),Box::new(field("r","b")));
        let facts=analyse(&e,["r"]);let Expr::Let(_,_,call,tail)=&e else{unreachable!()};let Expr::Call(_,args)=call.as_ref()else{unreachable!()};
        assert!(!facts.contains_field(&args[1]));assert!(facts.contains_field(tail));
        let Expr::Lambda(_,inner)=&args[2]else{unreachable!()};let Expr::Lambda(_,call)=inner.as_ref()else{unreachable!()};let Expr::Call(_,args)=call.as_ref()else{unreachable!()};
        let Expr::Lambda(_,inner)=&args[2]else{unreachable!()};let Expr::Lambda(_,body)=inner.as_ref()else{unreachable!()};assert!(!facts.contains_field(body));
    }
    #[test]
    fn unknown_closure_lifetime_is_not_released_by_a_later_loop(){
        let e=Expr::Let("closure".into(),None,Box::new(Expr::Lambda("i".into(),Box::new(field("r","a")))),
            Box::new(Expr::Let("result".into(),None,Box::new(loop_read("r")),Box::new(field("r","b")))));
        let facts=analyse(&e,["r"]);let Expr::Let(_,_,_,rest)=&e else{unreachable!()};let Expr::Let(_,_,_,tail)=rest.as_ref()else{unreachable!()};assert!(!facts.contains_field(tail));
    }
    fn mapping(name:&str,receiver:Expr,body:Expr)->Expr{
        Expr::Method(Box::new(receiver),name.into(),vec![Expr::Lambda("item".into(),Box::new(body))])
    }
    #[test]
    fn direct_method_captures_end_before_later_reads_and_other_branch_moves(){
        for method in ["map","map_indexed","filter","map_err"]{
            let call=mapping(method,v("xs"),field("r","a"));
            let e=Expr::Let("result".into(),None,Box::new(call.clone()),Box::new(field("r","b")));
            let facts=analyse(&e,["xs","r"]);let Expr::Let(_,_,call,tail)=&e else{unreachable!()};
            let Expr::Method(_,_,args)=call.as_ref()else{unreachable!()};let Expr::Lambda(_,body)=&args[0]else{unreachable!()};
            assert!(!facts.contains_field(body));assert!(facts.contains_field(tail));
            let e=Expr::Call("choose".into(),vec![Expr::Bool(true),v("r"),call.as_ref().clone()]);
            let facts=analyse(&e,["xs","r"]);let Expr::Call(_,arms)=&e else{unreachable!()};
            assert!(facts.contains(&arms[1]));
        }
    }
    #[test]
    fn method_receiver_aliases_and_callback_captures_stay_shared_until_return(){
        let e=Expr::Let("out".into(),None,Box::new(mapping("map",v("xs"),v("xs"))),Box::new(v("xs")));
        let facts=analyse(&e,["xs"]);let Expr::Let(_,_,call,tail)=&e else{unreachable!()};
        let Expr::Method(receiver,_,args)=call.as_ref()else{unreachable!()};let Expr::Lambda(_,body)=&args[0]else{unreachable!()};
        assert!(!facts.contains(receiver));assert!(!facts.contains(body));assert!(facts.contains(tail));
        let call=Expr::Method(Box::new(v("xs")),"zip".into(),vec![v("ys"),Expr::Lambda("a".into(),Box::new(Expr::Lambda("b".into(),Box::new(Expr::Call("pair".into(),vec![v("xs"),v("ys")])))))]);
        let facts=analyse(&call,["xs","ys"]);let Expr::Method(receiver,_,args)=&call else{unreachable!()};
        assert!(!facts.contains(receiver));assert!(!facts.contains(&args[0]));
    }
    #[test]
    fn unknown_and_preexisting_closure_loans_survive_known_methods(){
        for name in ["unknown","map"]{
            let call=mapping(name,v("xs"),field("r","a"));
            let rest=Expr::Let("out".into(),None,Box::new(call),Box::new(field("r","b")));
            let e=if name=="map"{Expr::Let("closure".into(),None,Box::new(Expr::Lambda("i".into(),Box::new(field("r","a")))),Box::new(rest))}else{rest};
            let facts=analyse(&e,["xs","r"]);
            assert!(facts.fields.is_empty());
        }
    }
    fn variant_fold(yes:Expr,no:Expr)->Expr{
        Expr::Method(Box::new(v("result")),"fold".into(),vec![
            Expr::Lambda("value".into(),Box::new(yes)),Expr::Lambda("error".into(),Box::new(no))])
    }
    #[test]
    fn variant_branches_can_move_final_captures_but_later_uses_keep_them_shared(){
        let e=variant_fold(v("xs"),v("xs"));let facts=analyse(&e,["result","xs"]);
        let Expr::Method(_,_,arms)=&e else{unreachable!()};
        for arm in arms{let Expr::Lambda(_,body)=arm else{unreachable!()};assert!(facts.contains(body));}
        let e=Expr::Call("pair".into(),vec![variant_fold(v("xs"),v("xs")),v("xs")]);
        let facts=analyse(&e,["result","xs"]);let Expr::Call(_,args)=&e else{unreachable!()};
        let Expr::Method(_,_,arms)=&args[0]else{unreachable!()};
        for arm in arms{let Expr::Lambda(_,body)=arm else{unreachable!()};assert!(!facts.contains(body));}
        assert!(facts.contains(&args[1]));
    }
    #[test]
    fn variant_branch_field_facts_respect_siblings_and_repeated_inner_callbacks(){
        let e=Expr::Call("pair".into(),vec![variant_fold(field("r","a"),field("r","a")),field("r","b")]);
        let facts=analyse(&e,["result","r"]);let Expr::Call(_,args)=&e else{unreachable!()};
        let Expr::Method(_,_,arms)=&args[0]else{unreachable!()};
        for arm in arms{let Expr::Lambda(_,body)=arm else{unreachable!()};assert!(facts.contains_field(body));}
        assert!(facts.contains_field(&args[1]));
        let e=variant_fold(loop_read("r"),field("r","a"));let facts=analyse(&e,["result","r"]);
        let Expr::Method(_,_,arms)=&e else{unreachable!()};let Expr::Lambda(_,body)=&arms[0]else{unreachable!()};
        let Expr::Call(_,args)=body.as_ref()else{unreachable!()};let Expr::Lambda(_,inner)=&args[2]else{unreachable!()};
        let Expr::Lambda(_,body)=inner.as_ref()else{unreachable!()};assert!(!facts.contains_field(body));
    }


    #[test]
    fn a_projection_before_a_split_can_be_final_even_when_its_root_is_not() {
        let split = Expr::Call(
            "choose".into(),
            vec![field("r", "flag"), field("r", "left"), field("r", "right")],
        );
        let facts = analyse(&split, ["r"]);
        let Expr::Call(_, args) = &split else {
            unreachable!()
        };
        for (i, e) in args.iter().enumerate() {
            let Expr::Field(base, _) = e else {
                unreachable!()
            };
            assert!(facts.contains_field(e));
            assert_eq!(facts.contains(base), i != 0);
            assert!(!facts.contains(e));
            assert!(!facts.contains_field(base));
        }
    }

    #[test]
    fn shadowed_binding_completes_independently_of_field_reads_in_a_sibling_branch() {
        let shadow = Expr::Let(
            "r".into(),
            None,
            Box::new(v("other")),
            Box::new(field("r", "flag")),
        );
        let split = Expr::Call(
            "choose".into(),
            vec![field("r", "flag"), shadow, field("r", "flag")],
        );
        let facts = analyse(&split, ["r", "other"]);
        let Expr::Call(_, args) = &split else {
            unreachable!()
        };
        let Expr::Let(_, _, value, body) = &args[1] else {
            unreachable!()
        };
        assert!(!facts.contains_field(&args[0]));
        assert!(facts.contains(value));
        for e in [body.as_ref(), &args[2]] {
            let Expr::Field(base, _) = e else {
                unreachable!()
            };
            assert!(facts.contains_field(e));
            assert!(facts.contains(base));
        }
    }

    #[test]
    fn exhausted_field_paths_discard_every_move_in_the_tree() {
        let mut path = v("r");
        for _ in 0..crate::nesting::limit(256) {
            path = Expr::Field(Box::new(path), "child".into());
        }
        let facts = analyse(&path, ["r"]);
        assert!(facts.contains_field(&path));
        let root = Expr::Call("pair".into(), vec![field("other", "value"), path]);
        let facts = analyse(&root, ["other", "r"]);
        assert!(facts.sites.is_empty() && facts.fields.is_empty());
    }

    #[test]
    fn projection_of_a_computed_record_visits_its_inputs_without_owning_them() {
        let call = Expr::Call("wrap".into(), vec![field("r", "value")]);
        let child = Expr::Field(Box::new(call), "child".into());
        let e = Expr::Field(Box::new(child), "item".into());
        let facts = analyse(&e, ["r"]);
        let Expr::Field(child, _) = &e else {
            unreachable!()
        };
        let Expr::Field(call, _) = child.as_ref() else {
            unreachable!()
        };
        let Expr::Call(_, args) = call.as_ref() else {
            unreachable!()
        };
        let Expr::Field(base, _) = &args[0] else {
            unreachable!()
        };
        assert!(facts.contains_field(&args[0]));
        assert!(facts.contains(base));
        assert!(!facts.contains_field(child));
        assert!(!facts.contains_field(&e));
    }
}
