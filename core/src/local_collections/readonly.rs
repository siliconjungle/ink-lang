//! Read capability for a single formal in a type-checked ordinary function.
//! A use must be a fixed map observation or a direct argument to another
//! proven observer. Copying a binding, even into an unused let, is a move.
use super::{owned, Expr, Function, Program, Type};
use std::collections::BTreeSet;

/// A backend may lend a map for this parameter during a synchronous call.
/// This fact describes the callee only. Callers must still check the place,
/// its lifetime, and competing moves during evaluation of other arguments.
/// It grants no permission to move an owner or share it with parallel tasks.
pub fn readonly_map_parameter(p: &Program, f: &Function, index: usize) -> bool {
    // Follow forwarding edges iteratively. A back edge cannot establish
    // its own loan, and diamonds need only one visit per formal.
    let mut pending = vec![(f, index, false)];
    let mut active = BTreeSet::new();
    let mut proven = BTreeSet::new();
    while let Some((callee, slot, leaving)) = pending.pop() {
        let id = (callee.name.as_str(), slot);
        if leaving {
            active.remove(&id);
            proven.insert(id);
            continue;
        }
        if proven.contains(&id) {
            continue;
        }
        let Some((name, ty @ Type::Map(..))) = callee.params.get(slot) else {
            return false;
        };
        if !active.insert(id) || owned(&callee.result, p) || crate::recursion::recursive(callee) {
            return false;
        }
        pending.push((callee, slot, true));
        let direct = |e: &Expr| matches!(e, Expr::Var(v) if v == name);
        let mut work = vec![&callee.body];
        while let Some(e) = work.pop() {
            match e {
                Expr::Let(n, _, value, _) if n == name => work.push(value),
                Expr::Lambda(n, _) if n == name => {}
                Expr::Method(receiver, method, args)
                    if direct(receiver)
                        && matches!(
                            method.as_str(),
                            "contains" | "get_or" | "keys" | "values" | "len"
                        ) =>
                {
                    // Defaults and keys can themselves transfer the map.
                    work.extend(args);
                }
                Expr::Call(target, args) if target == "parallel_map" => {
                    if args
                        .iter()
                        .any(|a| crate::analysis::references_free(a, name))
                    {
                        return false;
                    }
                }
                Expr::Method(_, method, _) if method == "map_parallel" => {
                    if crate::analysis::references_free(e, name) {
                        return false;
                    }
                }
                Expr::Call(target, args) if args.iter().any(direct) => {
                    let Some(next) = crate::declarations::function(p, target) else {
                        return false;
                    };
                    for (i, arg) in args.iter().enumerate() {
                        if direct(arg) {
                            if next.params.get(i).map(|pair| &pair.1) != Some(ty) {
                                return false;
                            }
                            pending.push((next, i, false));
                        } else {
                            work.push(arg);
                        }
                    }
                }
                _ if direct(e) => return false,
                _ => work.extend(crate::analysis::children(e)),
            }
        }
    }
    true
}
