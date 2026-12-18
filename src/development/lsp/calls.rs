//! Signature help on incomplete input. Only commas at the call's own nesting
//! level select the next argument. Source is never evaluated for editor hints.
use super::*;
use crate::syntax::MAX_SOURCE_TOKENS;
use signatures::Entry;

struct Frame {
    delimiter: char,
    callee: Option<usize>,
    argument: usize,
}

pub(super) fn active(text: &str, cursor: usize) -> Option<(usize, usize)> {
    let words = modules::tokens(text.get(..cursor)?, MAX_SOURCE_TOKENS).ok()?;
    let mut stack: Vec<Frame> = vec![];
    for (i, w) in words.iter().enumerate() {
        match w.text.as_str() {
            "(" | "[" | "{" => {
                let callee = if w.text == "("
                    && i > 0
                    && !matches!(words[i - 1].text.as_str(), "fn" | "if" | "return")
                    && !(i >= 2 && matches!(words[i - 2].text.as_str(), "fn" | "query" | "change"))
                    && words[i - 1]
                        .text
                        .starts_with(|c: char| c == '_' || c.is_ascii_alphabetic())
                {
                    Some(words[i - 1].end)
                } else {
                    None
                };
                stack.push(Frame {
                    delimiter: w.text.chars().next()?,
                    callee,
                    argument: 0,
                });
            }
            "," => {
                if let Some(frame) = stack.last_mut() {
                    frame.argument += 1;
                }
            }
            ")" | "}" | "]" => {
                let f = stack.pop()?;
                if !matches!(
                    (f.delimiter, w.text.as_str()),
                    ('(', ")") | ('[', "]") | ('{', "}")
                ) {
                    return None;
                }
            }
            _ => {}
        }
    }
    stack
        .into_iter()
        .rev()
        .find_map(|f| Some((f.callee?, f.argument)))
}

pub(super) fn lookup<'a>(
    receiver: Option<&'a str>,
    explicit: Option<&'a str>,
    name: &'a str,
) -> impl Iterator<Item = &'static Entry> + 'a {
    let set = if receiver.is_some() {
        signatures::methods()
    } else {
        signatures::entries()
    };
    set.iter().filter(move |item| {
        if !name.is_empty() && item.name != name {
            return false;
        }
        if let Some(ty) = explicit {
            return item
                .receiver
                .and_then(|s| s.split_once('<'))
                .is_some_and(|(base, _)| base == ty);
        }
        match (receiver, item.receiver) {
            (None, None) => true,
            (Some(r @ ("Buffer" | "Map" | "Table")), Some(t)) => r == t,
            (Some(_), Some(t)) => t.contains('<'),
            _ => false,
        }
    })
}

pub(super) fn completion(item: &Entry) -> Value {
    let kind = match item.kind {
        "type" => 7,
        "value" => 12,
        "method" => 2,
        "constructor" => 4,
        _ => 3,
    };
    json!({"label":item.name,"kind":kind,"detail":item.detail(),"documentation":item.hover()})
}
fn reply(signatures: Vec<Value>, argument: usize) -> Value {
    if signatures.is_empty() {
        return Value::Null;
    }
    let argc = |x: &Value| x["parameters"].as_array().map_or(0, Vec::len);
    let selected = signatures
        .iter()
        .position(|x| argc(x) > argument)
        .unwrap_or(0);
    let count = argc(&signatures[selected]);
    let mut response = json!({"activeSignature":selected,"signatures":signatures});
    if count > 0 {
        response["activeParameter"] = json!(argument.min(count - 1));
    }
    response
}
pub(super) fn builtin(entries: impl Iterator<Item = &'static Entry>, argument: usize) -> Value {
    reply(
        entries
            .filter(|e| matches!(e.kind, "function" | "method" | "constructor"))
            .flat_map(|e| &e.overloads)
            .map(|s| {
                let params = s
                    .parameters
                    .iter()
                    .map(|p| json!({"label":format!("{}: {}",p.name,p.ty)}))
                    .collect::<Vec<_>>();
                json!({"label":s.label,"documentation":s.documentation,"parameters":params})
            })
            .collect(),
        argument,
    )
}

// Split the actual declaration, including nested function and generic types.
// A lambda arrow's '>' is not the closing delimiter of a type argument.
fn parameter_labels(label: &str) -> Option<Vec<Value>> {
    let tokens = modules::tokens(label, MAX_SOURCE_TOKENS).ok()?;
    let i = tokens.iter().position(|w| w.text == "(")?;
    let mut start = tokens[i].end;
    let mut depth = 0;
    let mut labels = vec![];
    for (i, t) in tokens.iter().enumerate().skip(i + 1) {
        match t.text.as_str() {
            "," | ")" if depth == 0 => {
                let arg = label[start..t.start].trim();
                if !arg.is_empty() {
                    labels.push(json!({"label":arg}));
                }
                if t.text == ")" {
                    return Some(labels);
                }
                start = t.end;
            }
            "(" | "<" | "[" => depth += 1,
            ">" if tokens[i - 1].text == "-" => {}
            ")" | ">" | "]" if depth > 0 => depth -= 1,
            _ => {}
        }
    }
    None
}
pub(super) fn source(item: &Symbol, argument: usize) -> Value {
    if !matches!(item.kind.as_str(), "fn" | "query" | "change" | "task") {
        return Value::Null;
    }
    let Some(parameters) = parameter_labels(&item.signature) else {
        return Value::Null;
    };
    reply(
        vec![
            json!({"label":item.signature,"documentation":item.documentation,"parameters":parameters}),
        ],
        argument,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn calls_preserve_nested_lists_records_strings_and_callbacks() {
        let input = r#"top(/* a,b */ sub(1,2), [2,3], Point{x:2,y:3}, ",", fn(i,x)=>x, "#;
        assert_eq!(active(input, input.len()), Some((3, 5)));
        let nested = "top(1, a.next(1, [3,4], ";
        let (end, i) = active(nested, nested.len()).unwrap();
        assert_eq!((at(nested, end), i), ((Some("a"), "next"), 2));
        assert!(active("fn test(a:u32, ", 15).is_none());
        let labels =
            parameter_labels("fn f(a: Map<u32,List<T>>, b: fn(T, U) -> Result<T,E>, c: T) -> T")
                .unwrap();
        assert_eq!(labels.len(), 3);
        assert_eq!(labels[1]["label"], "b: fn(T, U) -> Result<T,E>");
    }
}
