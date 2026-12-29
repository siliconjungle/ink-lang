//! Lookup facts for one immutable program. Keep the wire representation in
//! declaration order. Repeated type inference during checking and lowering
//! can resolve a call by index without scanning every declaration again.
use crate::syntax::{Function, Program, Type};
use std::{
    cell::{OnceCell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
};

struct Index {
    program: *const Program,
    functions: Rc<HashMap<String, usize>>,
    owned: Option<HashSet<String>>,
}

// Only names and offsets are retained. The address is an identity test and
// never dereferenced. A different program always uses its own facts.
thread_local! {
    static CURRENT: RefCell<Option<Index>> = const { RefCell::new(None) };
}

struct Restore(Option<Index>);
impl Drop for Restore {
    fn drop(&mut self) {
        CURRENT.with(|slot| *slot.borrow_mut() = self.0.take());
    }
}

fn lookup<T>(p: &Program, read: impl FnOnce(&Index) -> T) -> Option<T> {
    CURRENT.with(|slot| {
        let index = slot.borrow();
        index
            .as_ref()
            .filter(|i| std::ptr::eq(i.program, p))
            .map(read)
    })
}

const MIN_INDEX_SIZE: usize = 24;

fn function_positions(p: &Program) -> Rc<HashMap<String, usize>> {
    let mut functions = HashMap::with_capacity(p.functions.len());
    for (i, f) in p.functions.iter().enumerate() {
        // Match iter().find() even before duplicate declarations are rejected.
        functions.entry(f.name.clone()).or_insert(i);
    }
    Rc::new(functions)
}

/// A surface expression can request several hints from the same temporary
/// program. Keep the names with that snapshot. Appending declarations updates
/// only those names and cannot change a snapshot held by an earlier caller.
/// Ownership still uses the current record declarations on every query.
#[derive(Clone)]
pub(crate) struct HintProgram {
    source: Program,
    positions: OnceCell<Rc<HashMap<String, usize>>>,
}

impl std::ops::Deref for HintProgram {
    type Target = Program;
    fn deref(&self) -> &Program {
        &self.source
    }
}

impl HintProgram {
    pub(crate) fn new(source: Program) -> Self {
        Self {
            source,
            positions: OnceCell::new(),
        }
    }

    pub(crate) fn push(&mut self, declaration: Function) {
        if let Some(positions) = self.positions.get_mut() {
            Rc::make_mut(positions)
                .entry(declaration.name.clone())
                .or_insert(self.source.functions.len());
        }
        self.source.functions.push(declaration);
    }

    pub(crate) fn replace(&mut self, index: usize, declaration: Function) {
        if self.source.functions[index].name != declaration.name {
            self.positions.take();
        }
        self.source.functions[index] = declaration;
    }

    pub(crate) fn insert_record(&mut self, name: String, fields: Vec<(String, Type)>) {
        self.source.records.insert(name, fields);
    }

    pub(crate) fn indexed<T>(&self, run: impl FnOnce() -> T) -> T {
        let p = &self.source;
        if p.functions.len() < MIN_INDEX_SIZE || lookup(p, |_| ()).is_some() {
            return run();
        }
        let index = Index {
            program: p,
            functions: self.positions.get_or_init(|| function_positions(p)).clone(),
            owned: None,
        };
        let _restore = Restore(CURRENT.with(|slot| slot.replace(Some(index))));
        run()
    }
}

/// Keep the program borrowed throughout the operation. This also isolates
/// nested compiler invocations and removes stale facts on unwinding.
pub fn indexed<T>(p: &Program, run: impl FnOnce() -> T) -> T {
    if (p.functions.len() < MIN_INDEX_SIZE && p.records.len() < MIN_INDEX_SIZE)
        || lookup(p, |i| i.owned.is_some()) == Some(true)
    {
        return run();
    }
    let index = Index {
        program: p,
        functions: function_positions(p),
        owned: Some(owned_records(p)),
    };
    let _restore = Restore(CURRENT.with(|slot| slot.replace(Some(index))));
    run()
}

/// Resolve the first declaration in source order. The returned offset is
/// always into this program, including outside an indexed scope.
pub fn resolve<'a>(p: &'a Program, name: &str) -> Option<(usize, &'a Function)> {
    match lookup(p, |i| i.functions.get(name).copied()) {
        Some(slot) => slot.and_then(|i| p.functions.get(i).map(|f| (i, f))),
        None => p.functions.iter().enumerate().find(|(_, f)| f.name == name),
    }
}

/// Resolve a function without copying its body or its signature.
pub fn function<'a>(p: &'a Program, name: &str) -> Option<&'a Function> {
    resolve(p, name).map(|(_, f)| f)
}

pub(crate) fn record_owns(p: &Program, name: &str) -> Option<bool> {
    lookup(p, |index| {
        index.owned.as_ref().map(|set| set.contains(name))
    })
    .flatten()
}

// Compute reachability backwards from direct owners. This covers mutually
// recursive records, including cycles where a buffer occurs after a back edge.
fn owned_records(p: &Program) -> HashSet<String> {
    fn edges<'a>(
        ty: &'a Type,
        parent: &'a str,
        parents: &mut HashMap<&'a str, Vec<&'a str>>,
        owners: &mut Vec<&'a str>,
    ) {
        match ty {
            Type::Map(..) | Type::Buffer(_) => owners.push(parent),
            Type::Named(n) => parents.entry(n).or_default().push(parent),
            Type::List(t) | Type::Option(t) | Type::Vector(t, _) => {
                edges(t, parent, parents, owners)
            }
            Type::Result(a, b) | Type::Table(a, b) => {
                edges(a, parent, parents, owners);
                edges(b, parent, parents, owners);
            }
            _ => {}
        }
    }
    let mut parents = HashMap::new();
    let mut owners = Vec::new();
    for (name, fields) in &p.records {
        for (_, ty) in fields {
            edges(ty, name, &mut parents, &mut owners);
        }
    }
    let mut found = HashSet::new();
    while let Some(name) = owners.pop() {
        if found.insert(name.to_owned()) {
            if let Some(more) = parents.remove(name) {
                owners.extend(more);
            }
        }
    }
    found
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{local_collections::owned, syntax::parse};

    fn source() -> Program {
        let mut p = parse("module Lookup; fn one()->u32 { return 1; }").unwrap();
        for i in 0..32 {
            let mut f = p.functions[0].clone();
            f.name = format!("call{i}");
            p.functions.push(f);
        }
        p
    }

    #[test]
    fn first_declaration_and_program_scope_survive_nested_calls_and_unwinding() {
        let mut p = source();
        let mut duplicate = p.functions[0].clone();
        duplicate.result = Type::Bool;
        p.functions.push(duplicate);
        let mut other = source();
        other.functions[0].name = "two".into();
        assert_eq!(resolve(&p, "one").unwrap().0, 0);
        indexed(&p, || {
            assert_eq!(resolve(&p, "one").unwrap().0, 0);
            assert_eq!(resolve(&p, "call31").unwrap().0, 32);
            assert_eq!(function(&p, "one").unwrap().result, Type::U32);
            assert!(function(&other, "one").is_none());
            let nested = std::panic::catch_unwind(|| {
                indexed(&other, || {
                    assert!(function(&other, "two").is_some());
                    assert!(function(&p, "two").is_none());
                    panic!("test unwinding");
                })
            });
            assert!(nested.is_err());
            assert!(lookup(&p, |_| ()).is_some());
        });
        assert!(lookup(&p, |_| ()).is_none());
        p.functions[0].name = "edited".into();
        indexed(&p, || {
            assert_eq!(resolve(&p, "one").unwrap().0, 33);
            assert_eq!(function(&p, "one").unwrap().result, Type::Bool);
            assert!(function(&p, "edited").is_some());
        });
        assert!(crate::check::check(&source()).is_ok());
    }

    #[test]
    fn ownership_matches_recursive_walk_in_cycles_and_after_an_edit() {
        let mut p = source();
        let named = |n: &str| Type::Named(n.to_owned());
        let wrap = |t| Type::Option(Box::new(t));
        p.records
            .insert("A".into(), vec![("b".into(), wrap(named("B")))]);
        p.records.insert(
            "B".into(),
            vec![("a".into(), Type::List(Box::new(named("A"))))],
        );
        p.records.insert(
            "C".into(),
            vec![(
                "value".into(),
                Type::Result(Box::new(named("B")), Box::new(Type::U32)),
            )],
        );
        p.records.insert("D".into(), vec![("v".into(), Type::Bool)]);
        for owns in [false, true] {
            if owns {
                p.records
                    .get_mut("B")
                    .unwrap()
                    .push(("items".into(), Type::Buffer(Box::new(Type::U32))));
            }
            let expected: Vec<_> = ["A", "B", "C", "D", "Missing"]
                .iter()
                .map(|n| owned(&named(n), &p))
                .collect();
            assert_eq!(expected, vec![owns, owns, owns, false, false]);
            indexed(&p, || {
                for (name, expected) in ["A", "B", "C", "D", "Missing"].iter().zip(expected) {
                    assert_eq!(record_owns(&p, name), Some(expected));
                    assert_eq!(owned(&named(name), &p), expected);
                }
            });
        }
    }

    #[test]
    fn hint_positions_follow_appends_and_replacements_only_in_the_edited_snapshot() {
        let before = HintProgram::new(source());
        before.indexed(|| assert_eq!(resolve(&before, "one").unwrap().0, 0));
        assert!(before.positions.get().is_some());
        let mut changed = before.clone();
        let mut extra = before.functions[0].clone();
        extra.name = "appended".into();
        changed.push(extra.clone());
        let mut replacement = before.functions[0].clone();
        replacement.result = Type::Bool;
        changed.push(replacement.clone());
        changed.indexed(|| {
            assert_eq!(resolve(&changed, "appended").unwrap().0, 33);
            assert_eq!(function(&changed, "one").unwrap().result, Type::U32);
        });
        changed.replace(0, replacement);
        changed.indexed(|| assert_eq!(function(&changed, "one").unwrap().result, Type::Bool));
        changed.replace(0, extra);
        changed.indexed(|| {
            assert_eq!(resolve(&changed, "appended").unwrap().0, 0);
            assert_eq!(resolve(&changed, "one").unwrap().0, 34);
        });
        before.indexed(|| {
            assert!(function(&before, "appended").is_none());
            assert_eq!(function(&before, "one").unwrap().result, Type::U32);
        });
    }

    #[test]
    fn hint_scope_does_not_cache_ownership_or_leak_across_nested_programs() {
        let mut hints = HintProgram::new(source());
        let mut other = source();
        other.functions[0].name = "other".into();
        let ty = Type::Named("R".to_owned());
        for (field, owns) in [
            (Type::Buffer(Box::new(Type::U32)), true),
            (Type::U32, false),
        ] {
            hints.insert_record("R".into(), vec![("value".into(), field)]);
            hints.indexed(|| {
                assert_eq!(record_owns(&hints, "R"), None);
                assert_eq!(owned(&ty, &hints), owns);
                indexed(&hints, || assert_eq!(record_owns(&hints, "R"), Some(owns)));
                assert_eq!(record_owns(&hints, "R"), None);
                indexed(&other, || {
                    assert!(function(&other, "one").is_none());
                    assert!(function(&hints, "one").is_some());
                });
                assert!(lookup(&hints, |_| ()).is_some());
            });
            assert!(lookup(&hints, |_| ()).is_none());
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            indexed(&other, || {
                hints.indexed(|| panic!("exit hint resolution"));
            })
        }));
        assert!(result.is_err());
        assert!(CURRENT.with(|slot| slot.borrow().is_none()));
    }
}
