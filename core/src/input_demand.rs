//! Conservative lexical field demand for fixed pure input representation conversion.
//! Algorithm choices remain ordinary checked source. Unknown operations/calls
//! demand complete values; whole-value observations never permit field elision.
use crate::core::{Expr, Function, Program, Type};
use std::collections::{BTreeMap, BTreeSet};
mod nested;
pub use nested::{paths, Demand};

const WALK_LIMIT: usize = 100_000;

#[derive(Clone, Default)]
struct Origin {
    rows: BTreeSet<usize>,
    lists: BTreeSet<usize>,
}
impl Origin {
    fn is_empty(&self) -> bool {
        self.rows.is_empty() && self.lists.is_empty()
    }
    // Missing bindings carry no input origin. A scalar can still
    // shadow an outer name that did have one.
    fn bind(self, env: &mut BTreeMap<String, Self>, name: &str) {
        if self.is_empty() {
            env.remove(name);
        } else {
            env.insert(name.to_owned(), self);
        }
    }
    fn union(&mut self, other: Self) {
        self.rows.extend(other.rows);
        self.lists.extend(other.lists);
    }
    fn elements(&self) -> Self {
        Self {
            rows: self.lists.clone(),
            lists: BTreeSet::new(),
        }
    }
    fn sequence(&self) -> Self {
        Self {
            lists: self.rows.clone(),
            rows: BTreeSet::new(),
        }
    }
}
/// None retains complete conversion. A set names every field the admitted body
/// may observe, including through callbacks and aliases. Only flat record roots
/// (or lists of records) are projected; nested field converters stay complete.
/// A binary32 vector root (or a list of them) is treated the same way, with its
/// components `x`, `y`, `z` and `w` as the fields: a set means the body reads
/// only scalar components and never observes the vector as a whole.
pub fn fields(function: &Function, program: &Program) -> Vec<Option<BTreeSet<String>>> {
    struct EmptyCall {
        depth: usize,
        start: usize,
        cutoffs: usize,
    }

    struct Walk<'a> {
        program: &'a Program,
        // A helper body is the same at every call site that reaches it.
        bounded: BTreeMap<&'a str, bool>,
        active: BTreeSet<&'a str>,
        // Only complete traversals of helpers with no input origins.
        // A cache hit counts all visited nodes, including descendants.
        empty_cost: BTreeMap<&'a str, (usize, usize)>,
        cutoffs: usize,
        nodes: usize,
        // Number of parameters still eligible for projection.
        open: usize,
        demands: Vec<Option<BTreeSet<String>>>,
    }
    impl<'a> Walk<'a> {
        fn charge(&mut self, nodes: usize) {
            self.nodes += nodes;
            if self.nodes > WALK_LIMIT {
                self.demands.fill(None);
                self.open = 0;
            }
        }
        fn close(&mut self, i: usize) {
            if self.demands[i].take().is_some() {
                self.open -= 1;
            }
        }
        fn whole(&mut self, origin: &Origin) {
            for i in origin.rows.iter().chain(&origin.lists) {
                self.close(*i);
            }
        }
        fn callback(
            &mut self,
            e: &Expr,
            args: &[Origin],
            env: &BTreeMap<String, Origin>,
        ) -> Origin {
            if args.is_empty() {
                return self.visit(e, env);
            }
            let Expr::Lambda(name, body) = e else {
                for arg in args {
                    self.whole(arg);
                }
                return self.visit(e, env);
            };
            let mut local = env.clone();
            args[0].clone().bind(&mut local, name);
            self.callback(body, &args[1..], &local)
        }
        fn visit<'e>(&mut self, mut e: &'e Expr, env: &BTreeMap<String, Origin>) -> Origin
        where
            'a: 'e,
        {
            // Lexical suffixes and named helper bodies are tail traversals.
            // Keep their environments and active names explicitly, rather than
            // multiplying host stack depth by each helper's binding sequence.
            let mut scope = std::borrow::Cow::Borrowed(env);
            let mut entered = Vec::new();
            let program = self.program;
            let result = loop {
                // Once all parameters require complete conversion, no
                // later use or budget cutoff can change the result.
                self.charge(1);
                if self.open == 0 {
                    break Origin::default();
                }
                let callee = match e {
                    Expr::Call(name, _) => crate::declarations::function(self.program, name),
                    _ => None,
                };
                match e {
                    Expr::Let(name, _, initial, body) => {
                        let origin = self.visit(initial, scope.as_ref());
                        if !origin.is_empty() || scope.contains_key(name) {
                            origin.bind(scope.to_mut(), name);
                        }
                        e = body;
                    }
                    Expr::Call(name, args) if callee.is_some() => {
                        let inputs: Vec<_> = args
                            .iter()
                            .map(|arg| self.visit(arg, scope.as_ref()))
                            .collect();
                        let function = callee.unwrap();
                        if function.params.len() != inputs.len()
                            || self.active.len() >= 64
                            || self.active.contains(name.as_str())
                            || !*self
                                .bounded
                                .entry(function.name.as_str())
                                .or_insert_with(|| bounded(&function.body))
                            || program.contracts.precondition_checks.contains_key(name)
                        {
                            // A cutoff can depend on the call stack. Do not
                            // cache a traversal that encountered one.
                            self.cutoffs += 1;
                            for input in &inputs {
                                self.whole(input);
                            }
                            break Origin::default();
                        }
                        // A named callee has no access to the caller's local
                        // bindings. With no incoming origins it can neither
                        // observe a root nor return one. Only reuse at the
                        // same or a shallower depth, where a previously
                        // complete walk cannot hit the call-depth cutoff.
                        let depth = self.active.len();
                        let empty = inputs.iter().all(Origin::is_empty);
                        if empty {
                            if let Some(&(known_depth, charge)) = self.empty_cost.get(name.as_str())
                            {
                                if depth <= known_depth {
                                    self.charge(charge);
                                    break Origin::default();
                                }
                            }
                        }
                        let local = function
                            .params
                            .iter()
                            .zip(inputs)
                            .filter(|(_, input)| !input.is_empty())
                            .map(|((param, _), input)| (param.clone(), input))
                            .collect();
                        let name = function.name.as_str();
                        self.active.insert(name);
                        let start = empty.then_some(EmptyCall {
                            depth,
                            start: self.nodes,
                            cutoffs: self.cutoffs,
                        });
                        entered.push((name, start));
                        scope = std::borrow::Cow::Owned(local);
                        e = &function.body;
                    }
                    _ => break self.visit_inner(e, scope.as_ref()),
                }
            };
            for (name, start) in entered {
                self.active.remove(name);
                if let Some(call) = start {
                    if self.open > 0 && self.cutoffs == call.cutoffs {
                        self.empty_cost
                            .insert(name, (call.depth, self.nodes - call.start));
                    }
                }
            }
            result
        }
        fn visit_inner(&mut self, e: &Expr, env: &BTreeMap<String, Origin>) -> Origin {
            match e {
                Expr::Var(n) => env.get(n).cloned().unwrap_or_default(),
                Expr::Field(receiver, field) => {
                    let origin = self.visit(receiver, env);
                    for i in origin.rows {
                        if let Some(fields) = &mut self.demands[i] {
                            fields.insert(field.clone());
                        }
                    }
                    // Reading a nested value converts the complete declared
                    // field, so its subsequent uses need no root provenance.
                    for i in origin.lists {
                        self.close(i);
                    }
                    Origin::default()
                }
                Expr::Method(receiver, name, args)
                    if [
                        "map",
                        "filter",
                        "map_indexed",
                        "zip",
                        "take",
                        "drop",
                        "concat",
                    ]
                    .contains(&name.as_str())
                        && args.len() == if name == "zip" { 2 } else { 1 } =>
                {
                    let source = self.visit(receiver, env);
                    self.whole(&Origin {
                        rows: source.rows.clone(),
                        ..Default::default()
                    });
                    match name.as_str() {
                        "map" => self
                            .callback(&args[0], &[source.elements()], env)
                            .sequence(),
                        "map_indexed" => self
                            .callback(&args[0], &[Origin::default(), source.elements()], env)
                            .sequence(),
                        "filter" => {
                            let result = self.callback(&args[0], &[source.elements()], env);
                            self.whole(&result);
                            source
                        }
                        "zip" => {
                            let other = self.visit(&args[0], env);
                            self.whole(&Origin {
                                rows: other.rows.clone(),
                                ..Default::default()
                            });
                            self.callback(&args[1], &[source.elements(), other.elements()], env)
                                .sequence()
                        }
                        "take" | "drop" => {
                            let count = self.visit(&args[0], env);
                            self.whole(&count);
                            source
                        }
                        "concat" => {
                            let mut result = source;
                            result.union(self.visit(&args[0], env));
                            result
                        }
                        _ => unreachable!(),
                    }
                }
                Expr::Call(name, args)
                    if ["foldr", "foldl", "fold_until"].contains(&name.as_str())
                        && args.len() == if name == "fold_until" { 4 } else { 3 } =>
                {
                    let source = self.visit(&args[0], env);
                    self.whole(&Origin {
                        rows: source.rows.clone(),
                        ..Default::default()
                    });
                    let initial = self.visit(&args[1], env);
                    // The accumulator may carry input rows between iterations.
                    // Demand it completely rather than assume a fixed point.
                    self.whole(&initial);
                    if name == "fold_until" {
                        let stop =
                            self.callback(&args[2], &[source.elements(), Origin::default()], env);
                        self.whole(&stop);
                    }
                    let result = self.callback(
                        &args[args.len() - 1],
                        &[source.elements(), Origin::default()],
                        env,
                    );
                    self.whole(&result);
                    Origin::default()
                }
                Expr::Call(name, args)
                    if ["count", "length"].contains(&name.as_str()) && args.len() == 1 =>
                {
                    let source = self.visit(&args[0], env);
                    self.whole(&Origin {
                        rows: source.rows,
                        ..Default::default()
                    });
                    Origin::default()
                }
                Expr::Call(name, args) if name == "choose" && args.len() == 3 => {
                    let condition = self.visit(&args[0], env);
                    self.whole(&condition);
                    let mut result = self.visit(&args[1], env);
                    result.union(self.visit(&args[2], env));
                    result
                }
                Expr::Lambda(name, body) => {
                    let mut local = env.clone();
                    local.remove(name);
                    let result = self.visit(body, &local);
                    self.whole(&result);
                    Origin::default()
                }
                _ => {
                    for child in crate::analysis::children(e) {
                        let origin = self.visit(child, env);
                        self.whole(&origin);
                    }
                    Origin::default()
                }
            }
        }
    }
    if !bounded(&function.body) {
        return vec![None; function.params.len()];
    }
    let mut w = Walk {
        program,
        bounded: BTreeMap::new(),
        active: BTreeSet::from([function.name.as_str()]),
        empty_cost: BTreeMap::new(),
        cutoffs: 0,
        nodes: 0,
        open: 0,
        demands: vec![None; function.params.len()],
    };
    let mut env = BTreeMap::new();
    for (i, (name, ty)) in function.params.iter().enumerate() {
        let (carrier, list) = match ty {
            Type::List(t) => (t.as_ref(), true),
            t => (t, false),
        };
        // A binary32 vector is observed component by component, as a record
        // is field by field: `v.x` is a read of one scalar. A root every use
        // of which is such a read needs no converted image of its own. Whole
        // uses (escape, equality, an unknown operation) close it, as below.
        let components = matches!(carrier,Type::Vector(element,_)if **element==Type::F32);
        if components || matches!(carrier,Type::Named(n)if program.records.contains_key(n)) {
            w.demands[i] = Some(BTreeSet::new());
            w.open += 1;
            env.insert(
                name.clone(),
                if list {
                    Origin {
                        lists: BTreeSet::from([i]),
                        ..Default::default()
                    }
                } else {
                    Origin {
                        rows: BTreeSet::from([i]),
                        ..Default::default()
                    }
                },
            );
        }
    }
    // No parameter can receive a field projection. Every possible traversal,
    // including budget exhaustion, returns this same complete-conversion vector.
    if env.is_empty() {
        return w.demands;
    }
    // The caller may already be checking or lowering the entire module.
    // Share its declaration index, but keep demands and budgets per walk.
    crate::declarations::indexed(program, || {
        let result = w.visit(&function.body, &env);
        w.whole(&result);
        w.demands
    })
}

// Check each reachable helper before recursion; the shared visit budget also
// bounds repeated expansion of a DAG. Exceeding it closes every projection.
fn bounded(body: &Expr) -> bool {
    let mut pending = vec![(body, 0usize)];
    let mut nodes = 0;
    while let Some((e, depth)) = pending.pop() {
        nodes += 1;
        if depth > crate::nesting::limit(128) || nodes > WALK_LIMIT {
            return false;
        }
        pending.extend(
            crate::analysis::children(e)
                .into_iter()
                .map(|e| (e, depth + 1)),
        );
    }
    true
}
