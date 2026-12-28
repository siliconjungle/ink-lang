//! Nested demand for borrowed input conversion, not permission to skip source work.
use crate::core::{Expr, Function, Program, Type};
use std::collections::{BTreeMap, BTreeSet};

/// A complete subtree, selected record fields, or the shape of list elements.
/// Empty records still retain the record itself; list lengths are unchanged.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Demand {
    All,
    Record(BTreeMap<String, Demand>),
    List(Box<Demand>),
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
enum Part {
    Field(String),
    Element,
}
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct Place {
    parameter: usize,
    path: Vec<Part>,
    // Lists constructed by map are not paths in the original input.
    lists: usize,
}
type Origin = BTreeSet<Place>;
type Env = BTreeMap<String, Origin>;

struct Walk<'a> {
    program: &'a Program,
    parameters: &'a [(String, Type)],
    active: BTreeSet<String>,
    checked: BTreeMap<&'a str, bool>,
    demands: Vec<Demand>,
    visits: usize,
    copies: usize,
    exhausted: bool,
}

fn empty(ty: &Type, program: &Program, depth: usize) -> Demand {
    if depth > 32 {
        return Demand::All;
    }
    match ty {
        Type::Named(name) if program.records.contains_key(name) => Demand::Record(BTreeMap::new()),
        Type::List(element) => match empty(element, program, depth + 1) {
            Demand::All => Demand::All,
            child => Demand::List(Box::new(child)),
        },
        _ => Demand::All,
    }
}

impl<'a> Walk<'a> {
    fn fail(&mut self) {
        self.exhausted = true;
        self.demands.fill(Demand::All);
    }
    fn copy(&mut self, origin: &Origin) -> Origin {
        let work = origin.iter().map(|p| p.path.len() + 1).sum::<usize>();
        if self.exhausted || work > self.copies {
            self.fail();
            return Origin::new();
        }
        self.copies -= work;
        origin.clone()
    }
    fn environment(&mut self, env: &Env) -> Env {
        if self.exhausted || env.len() > self.copies {
            self.fail();
            return Env::new();
        }
        self.copies -= env.len();
        env.iter()
            .map(|(name, origin)| (name.clone(), self.copy(origin)))
            .collect()
    }
    fn ty(&self, place: &Place) -> Option<&'a Type> {
        let mut ty = &self.parameters.get(place.parameter)?.1;
        for part in &place.path {
            ty = match (part, ty) {
                (Part::Element, Type::List(element)) => element,
                (Part::Field(field), Type::Named(name)) => {
                    &self
                        .program
                        .records
                        .get(name)?
                        .iter()
                        .find(|(name, _)| name == field)?
                        .1
                }
                _ => return None,
            };
        }
        Some(ty)
    }
    fn mark(&mut self, place: &Place, whole: bool) {
        if self.exhausted {
            return;
        }
        if place.path.len() > 32 || place.lists > 32 {
            self.fail();
            return;
        }
        let Some(mut ty) = self.parameters.get(place.parameter).map(|(_, ty)| ty) else {
            self.fail();
            return;
        };
        let mut demand = &mut self.demands[place.parameter];
        for part in &place.path {
            if matches!(demand, Demand::All) {
                return;
            }
            match (part, ty) {
                (Part::Element, Type::List(element)) => {
                    let Demand::List(child) = demand else {
                        *demand = Demand::All;
                        return;
                    };
                    ty = element;
                    demand = child;
                }
                (Part::Field(field), Type::Named(name)) => {
                    let Some(fields) = self.program.records.get(name) else {
                        *demand = Demand::All;
                        return;
                    };
                    let Some((_, child)) = fields.iter().find(|(name, _)| name == field) else {
                        *demand = Demand::All;
                        return;
                    };
                    let Demand::Record(selected) = demand else {
                        *demand = Demand::All;
                        return;
                    };
                    demand = selected
                        .entry(field.clone())
                        .or_insert_with(|| empty(child, self.program, 0));
                    ty = child;
                }
                _ => {
                    *demand = Demand::All;
                    return;
                }
            }
        }
        if whole {
            *demand = Demand::All;
        }
    }
    fn whole(&mut self, origin: &Origin) {
        for place in origin {
            self.mark(place, true);
        }
    }
    fn elements(&mut self, origin: &Origin) -> Origin {
        let mut result = self.copy(origin);
        result = result
            .into_iter()
            .map(|mut place| {
                if place.lists > 0 {
                    place.lists -= 1;
                } else {
                    place.path.push(Part::Element);
                }
                place
            })
            .collect();
        result
    }
    fn sequence(&mut self, origin: Origin) -> Origin {
        if origin.iter().any(|p| p.lists >= 32) {
            self.fail();
            return Origin::new();
        }
        origin
            .into_iter()
            .map(|mut place| {
                place.lists += 1;
                place
            })
            .collect()
    }
    fn union(&mut self, mut left: Origin, right: Origin) -> Origin {
        if left.len() + right.len() > 512 {
            self.fail();
            return Origin::new();
        }
        left.extend(right);
        left
    }
    fn callback(&mut self, expression: &'a Expr, args: &[Origin], env: &Env) -> Origin {
        if args.is_empty() {
            return self.visit(expression, env);
        }
        let Expr::Lambda(name, body) = expression else {
            for arg in args {
                self.whole(arg);
            }
            return self.visit(expression, env);
        };
        let mut local = self.environment(env);
        local.insert(name.clone(), self.copy(&args[0]));
        self.callback(body, &args[1..], &local)
    }
    fn visit(&mut self, mut expression: &'a Expr, env: &Env) -> Origin {
        let mut local = std::borrow::Cow::Borrowed(env);
        let mut entered = Vec::new();
        let result = loop {
            if self.exhausted || self.visits == 0 {
                self.fail();
                break Origin::new();
            }
            self.visits -= 1;
            let callee = match expression {
                Expr::Call(name, _) => crate::declarations::function(self.program, name),
                _ => None,
            };
            match expression {
                Expr::Let(name, _, initial, body) => {
                    let value = self.visit(initial, local.as_ref());
                    if matches!(local, std::borrow::Cow::Borrowed(_)) {
                        local = std::borrow::Cow::Owned(self.environment(local.as_ref()));
                    }
                    local.to_mut().insert(name.clone(), value);
                    expression = body;
                }
                Expr::Call(name, args) if callee.is_some() => {
                    let inputs: Vec<_> =
                        args.iter().map(|e| self.visit(e, local.as_ref())).collect();
                    let function = callee.unwrap();
                    if function.params.len() != inputs.len()
                        || self.active.len() >= 64
                        || self.active.contains(name)
                        || !*self
                            .checked
                            .entry(function.name.as_str())
                            .or_insert_with(|| super::bounded(&function.body))
                        || self
                            .program
                            .contracts
                            .precondition_checks
                            .contains_key(name)
                    {
                        for input in &inputs {
                            self.whole(input);
                        }
                        break Origin::new();
                    }
                    local = std::borrow::Cow::Owned(
                        function
                            .params
                            .iter()
                            .zip(inputs)
                            .map(|((name, _), value)| (name.clone(), value))
                            .collect(),
                    );
                    self.active.insert(name.clone());
                    entered.push(name.clone());
                    expression = &function.body;
                }
                _ => break self.inner(expression, local.as_ref()),
            }
        };
        for name in entered {
            self.active.remove(&name);
        }
        result
    }
    fn inner(&mut self, expression: &'a Expr, env: &Env) -> Origin {
        match expression {
            Expr::Var(name) => env.get(name).map(|v| self.copy(v)).unwrap_or_default(),
            Expr::Field(receiver, field) => {
                let source = self.visit(receiver, env);
                let mut result = Origin::new();
                for mut place in source {
                    if place.lists != 0 || !matches!(self.ty(&place), Some(Type::Named(_))) {
                        self.mark(&place, true);
                        continue;
                    }
                    place.path.push(Part::Field(field.clone()));
                    // Retain the field access even when its value is unused.
                    self.mark(&place, false);
                    result.insert(place);
                }
                result
            }
            Expr::Method(receiver, name, args)
                if [
                    "map",
                    "map_indexed",
                    "filter",
                    "zip",
                    "take",
                    "drop",
                    "concat",
                ]
                .contains(&name.as_str())
                    && args.len() == if name == "zip" { 2 } else { 1 } =>
            {
                let source = self.visit(receiver, env);
                let elements = self.elements(&source);
                match name.as_str() {
                    "map" => {
                        let value = self.callback(&args[0], &[elements], env);
                        self.sequence(value)
                    }
                    "map_indexed" => {
                        let value = self.callback(&args[0], &[Origin::new(), elements], env);
                        self.sequence(value)
                    }
                    "filter" => {
                        let value = self.callback(&args[0], &[elements], env);
                        self.whole(&value);
                        source
                    }
                    "zip" => {
                        let other = self.visit(&args[0], env);
                        let other = self.elements(&other);
                        let value = self.callback(&args[1], &[elements, other], env);
                        self.sequence(value)
                    }
                    "take" | "drop" => {
                        let count = self.visit(&args[0], env);
                        self.whole(&count);
                        source
                    }
                    "concat" => {
                        let other = self.visit(&args[0], env);
                        self.union(source, other)
                    }
                    _ => unreachable!(),
                }
            }
            Expr::Call(name, args)
                if ["foldr", "foldl", "fold_until"].contains(&name.as_str())
                    && args.len() == if name == "fold_until" { 4 } else { 3 } =>
            {
                let source = self.visit(&args[0], env);
                let elements = self.elements(&source);
                let initial = self.visit(&args[1], env);
                self.whole(&initial);
                if name == "fold_until" {
                    let stop_elements = self.copy(&elements);
                    let value = self.callback(&args[2], &[stop_elements, Origin::new()], env);
                    self.whole(&value);
                }
                let value = self.callback(&args[args.len() - 1], &[elements, Origin::new()], env);
                self.whole(&value);
                Origin::new()
            }
            Expr::Call(name, args)
                if ["count", "length"].contains(&name.as_str()) && args.len() == 1 =>
            {
                self.visit(&args[0], env);
                Origin::new()
            }
            Expr::Call(name, args) if name == "choose" && args.len() == 3 => {
                let condition = self.visit(&args[0], env);
                self.whole(&condition);
                let left = self.visit(&args[1], env);
                let right = self.visit(&args[2], env);
                self.union(left, right)
            }
            Expr::Lambda(name, body) => {
                let mut local = self.environment(env);
                local.insert(name.clone(), Origin::new());
                let result = self.visit(body, &local);
                self.whole(&result);
                Origin::new()
            }
            _ => {
                for child in crate::analysis::children(expression) {
                    let value = self.visit(child, env);
                    self.whole(&value);
                }
                Origin::new()
            }
        }
    }
}

/// Source-bound nested record demand. This describes borrowed conversion only:
/// eager captures, public validation, result detachment and source work remain separate.
/// Unknown consumers, recursion and bounded-analysis exhaustion retain full subtrees.
pub fn paths(function: &Function, program: &Program) -> Vec<Demand> {
    if !super::bounded(&function.body) {
        return vec![Demand::All; function.params.len()];
    }
    let demands: Vec<_> = function
        .params
        .iter()
        .map(|(_, ty)| empty(ty, program, 0))
        .collect();
    if demands.iter().all(|d| matches!(d, Demand::All)) {
        return demands;
    }
    let mut env = Env::new();
    for (parameter, ((name, _), demand)) in function.params.iter().zip(&demands).enumerate() {
        if !matches!(demand, Demand::All) {
            env.insert(
                name.clone(),
                BTreeSet::from([Place {
                    parameter,
                    path: vec![],
                    lists: 0,
                }]),
            );
        }
    }
    let mut walk = Walk {
        program,
        parameters: &function.params,
        active: BTreeSet::from([function.name.clone()]),
        checked: BTreeMap::new(),
        demands,
        visits: 100_000,
        copies: 200_000,
        exhausted: false,
    };
    // The caller may already be checking or lowering the entire module.
    // Share its declaration index, but keep demands and budgets per walk.
    crate::declarations::indexed(program, || {
        let result = walk.visit(&function.body, &env);
        walk.whole(&result);
        walk.demands
    })
}
