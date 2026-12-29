//! Failure-only observations. These carry no typing, identity, or execution
//! authority. The checker must independently reproduce the exact same error.
use crate::core::{Expr, Program, Statement};
use std::cell::RefCell;

struct Recording {
    message: String,
    terms: Vec<usize>,
}
thread_local! {
    static ACTIVE: RefCell<Option<Recording>> = const { RefCell::new(None) };
}

/// A diagnostic replay follows the original order of speculative hints.
pub(crate) fn recording() -> bool {
    ACTIVE.with(|slot| slot.borrow().is_some())
}

struct Reset;
impl Drop for Reset {
    fn drop(&mut self) {
        ACTIVE.with(|slot| *slot.borrow_mut() = None);
    }
}

#[cold]
pub(crate) fn note(e: &Expr, error: &str) {
    ACTIVE.with(|slot| {
        let mut recording = slot.borrow_mut();
        if let Some(trace) = recording.as_mut() {
            if trace.message == error && trace.terms.len() < 256 {
                trace.terms.push(std::ptr::from_ref(e) as usize);
            }
        }
    });
}

/// Expressions are identified by structure and source occurrence within a
/// single declaration. Addresses never escape the lifetime of the replay.
#[derive(Debug)]
pub struct Failure<'a> {
    pub declaration: &'a str,
    pub term: &'a Expr,
    pub occurrence: usize,
    pub count: usize,
}

fn roots<'a>(body: &'a [Statement], out: &mut Vec<&'a Expr>) {
    for statement in body {
        match statement {
            Statement::Let(_, _, value)
            | Statement::Return(value)
            | Statement::Emit(_, value)
            | Statement::Expr(value) => out.push(value),
            Statement::If(test, yes, no) => {
                out.push(test);
                roots(yes, out);
                roots(no, out);
            }
        }
    }
}

fn locate_in<'a>(
    declaration: &'a str,
    roots: &[&'a Expr],
    terms: &std::collections::BTreeMap<usize, usize>,
    outer: usize,
) -> Option<Failure<'a>> {
    let mut pending = roots.iter().map(|&term| (term, None)).collect::<Vec<_>>();
    let mut sites = std::collections::BTreeMap::new();
    while let Some((term, parent)) = pending.pop() {
        let current = terms.get(&(std::ptr::from_ref(term) as usize)).copied();
        if let Some(key) = current {
            sites.insert(key, (term, parent));
        }
        pending.extend(
            crate::analysis::children(term)
                .into_iter()
                .map(|child| (child, current.or(parent))),
        );
    }
    // A speculative hint can fail with the same message as a later actual
    // error. Follow only the final propagation chain, from the last reported
    // outer expression to its most recent failing descendant in this tree.
    let mut index = outer;
    let mut term = sites.get(&index)?.0;
    while let Some((&key, &(child, _))) = sites
        .range(..index)
        .rev()
        .find(|(_, (_, parent))| *parent == Some(index))
    {
        index = key;
        term = child;
    }
    let (mut occurrence, mut count) = (0, 0);
    for root in roots {
        crate::analysis::walk(root, |candidate| {
            if candidate == term {
                if std::ptr::eq(candidate, term) {
                    occurrence = count;
                }
                count += 1;
            }
        });
    }
    Some(Failure {
        declaration,
        term,
        occurrence,
        count,
    })
}

/// Use only after a failed check of an elaborated, structurally bounded
/// source program. Trace the innermost expression under the final failure.
pub fn locate<'a>(program: &'a Program, error: &str) -> Option<Failure<'a>> {
    crate::core::validate(program).ok()?;
    ACTIVE.with(|slot| {
        let mut recording = slot.borrow_mut();
        if recording.is_some() {
            return None;
        }
        *recording = Some(Recording {
            message: error.to_owned(),
            terms: vec![],
        });
        Some(())
    })?;
    let _guard = Reset;
    if crate::check::check(program).err().as_deref() != Some(error) {
        return None;
    }
    let recorded = ACTIVE.with(|slot| slot.borrow_mut().take())?;
    if recorded.terms.is_empty() || recorded.terms.len() >= 256 {
        return None;
    }
    let mut terms = std::collections::BTreeMap::new();
    let outer = recorded.terms.len() - 1;
    for (i, key) in recorded.terms.into_iter().enumerate() {
        terms.insert(key, i);
    }
    for f in &program.functions {
        if let Some(site) = locate_in(&f.name, &[&f.body], &terms, outer) {
            return Some(site);
        }
    }
    for k in &program.keeps {
        if let Some(site) = locate_in(&k.name, &[&k.value], &terms, outer) {
            return Some(site);
        }
    }
    for action in &program.actions {
        let mut values = vec![];
        roots(&action.body, &mut values);
        if let Some(site) = locate_in(&action.name, &values, &terms, outer) {
            return Some(site);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_discarded_hint_does_not_steal_a_later_failure_with_identical_text() {
        let earlier = Expr::Num(1);
        let current = Expr::Call("pair".into(), vec![Expr::Bool(false), Expr::Bool(false)]);
        let Expr::Call(_, xs) = &current else {
            unreachable!()
        };
        let addresses = [&earlier, &xs[0], &xs[1], &current]
            .into_iter()
            .enumerate()
            .map(|(n, t)| (std::ptr::from_ref(t) as usize, n))
            .collect();
        assert!(locate_in("prior", &[&earlier], &addresses, 3).is_none());
        let site = locate_in("current", &[&current], &addresses, 3).unwrap();
        assert_eq!((site.occurrence, site.count), (1, 2));
    }
}
