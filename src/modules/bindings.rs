//! Resolve value bindings before expanding qualified module references.
//! The core parser still owns syntax and type diagnostics. The linker needs
//! only the lifetime of names that also occur in the import table.
use super::Token;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct Scope<'a> {
    // Use the innermost open delimiter to distinguish a comma ending a
    // callback from a comma in a nested call, record, or list.
    expression: Vec<&'a str>,
    block: Vec<&'a str>,
    pending_local: Option<&'a str>,
    parameters: Vec<&'a str>,
}

fn end<'a>(names: &mut Vec<&'a str>, active: &mut BTreeMap<&'a str, usize>) {
    for name in names.drain(..) {
        let depth = active.get_mut(name).unwrap();
        *depth -= 1;
        if *depth == 0 {
            active.remove(name);
        }
    }
}

/// Token offsets at which `alias.member` starts with a lexical value.
pub(super) fn local_receivers(tokens: &[Token], aliases: &BTreeSet<String>) -> BTreeSet<usize> {
    let mut receivers = BTreeSet::new();
    if aliases.is_empty() {
        return receivers;
    }
    let word = |i: usize| tokens.get(i).map_or("", |t| t.text.as_str());
    let mut active = BTreeMap::new();
    let mut scopes = vec![Scope::default()];
    let mut opens = vec![];
    for (i, token) in tokens.iter().enumerate() {
        let name = token.text.as_str();
        if word(i + 1) == "." && active.contains_key(name) {
            receivers.insert(i);
        }
        let scope = scopes.last_mut().unwrap();
        match name {
            "let" | "var" if aliases.contains(word(i + 1)) => {
                // let x = x.start() uses the outer binding in the initializer.
                scope.pending_local = Some(word(i + 1));
            }
            "for" if aliases.contains(word(i + 1)) && word(i + 2) == "in" => {
                scope.parameters.push(word(i + 1));
            }
            "(" | "[" | "{" => {
                let mut inner = Scope::default();
                if name == "{" {
                    inner.block = std::mem::take(&mut scope.parameters);
                    for &param in &inner.block {
                        *active.entry(param).or_default() += 1;
                    }
                }
                opens.push(i);
                scopes.push(inner);
            }
            ")" | "]" | "}" => {
                let Some(open) = opens.pop() else { continue };
                end(&mut scope.expression, &mut active);
                end(&mut scope.block, &mut active);
                scopes.pop();
                if name != ")" || word(open) != "(" {
                    continue;
                }
                let parent = scopes.last_mut().unwrap();
                if word(i + 1) == "=" && word(i + 2) == ">" {
                    // A lambda or a match arm. Bind only its own parameters.
                    for p in open + 1..i {
                        if (p == open + 1 || word(p - 1) == ",") && aliases.contains(word(p)) {
                            parent.expression.push(word(p));
                            *active.entry(word(p)).or_default() += 1;
                        }
                    }
                } else if opens.is_empty() {
                    // Only typed, named declaration parameters at module level.
                    for p in open + 1..i {
                        if word(p + 1) == ":" && aliases.contains(word(p)) {
                            parent.parameters.push(word(p));
                        }
                    }
                }
            }
            "," | ";" => {
                end(&mut scope.expression, &mut active);
                if name == ";" {
                    scope.parameters.clear();
                    if let Some(local) = scope.pending_local.take() {
                        scope.block.push(local);
                        *active.entry(local).or_default() += 1;
                    }
                }
            }
            _ => {}
        }
    }
    receivers
}
