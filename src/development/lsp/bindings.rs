//! Lexical hints from explicit declarations only. Incomplete documents never
//! grant permission to load a file or assert that a type is checked.
use super::*;
use crate::modules::Token;
use crate::syntax::MAX_SOURCE_TOKENS;

fn name(token: &Token) -> bool {
    token
        .text
        .starts_with(|c: char| c == '_' || c.is_ascii_alphabetic())
        && token.text.chars().all(identifier)
}
fn symbol(path: &Path, module: &str, kind: &str, text: &str, word: &Token, end: usize) -> Symbol {
    let before = &text[..word.start];
    Symbol {
        name: word.text.clone(),
        kind: kind.into(),
        signature: text[word.start..end].trim().into(),
        documentation: String::new(),
        path: path.into(),
        module: module.into(),
        line: before.bytes().filter(|&b| b == b'\n').count() + 1,
        column: before.rsplit('\n').next().unwrap_or("").chars().count() + 1,
        utf16_column: before
            .rsplit('\n')
            .next()
            .unwrap_or("")
            .encode_utf16()
            .count(),
        start: word.start,
        end: word.end,
    }
}

// A field or parameter list may contain nested callback and container types.
fn typed(path: &Path, module: &str, kind: &str, text: &str, words: &[Token]) -> Vec<Symbol> {
    let mut result = vec![];
    let mut start = 0;
    let mut depth = 0;
    for (i, word) in words.iter().enumerate() {
        match word.text.as_str() {
            "," | ")" | "}" if depth == 0 => {
                if i >= start + 3 && name(&words[start]) && words[start + 1].text == ":" {
                    result.push(symbol(
                        path,
                        module,
                        kind,
                        text,
                        &words[start],
                        words[i - 1].end,
                    ));
                }
                if word.text != "," {
                    break;
                }
                start = i + 1;
            }
            "<" | "(" => depth += 1,
            ">" if i > 0 && words[i - 1].text == "-" => {}
            ">" | ")" if depth > 0 => depth -= 1,
            _ => {}
        }
    }
    result
}
pub(super) fn fields(items: &[Symbol], record: &str, text: &str) -> Vec<Symbol> {
    let Some(owner) = items
        .iter()
        .find(|s| s.name == record && s.kind == "record")
    else {
        return vec![];
    };
    let Some(end) = text[owner.end..].find('}') else {
        return vec![];
    };
    let Ok(mut words) = modules::tokens(&text[owner.end..=owner.end + end], MAX_SOURCE_TOKENS)
    else {
        return vec![];
    };
    for token in &mut words {
        token.start += owner.end;
        token.end += owner.end;
    }
    let Some(open) = words.iter().position(|w| w.text == "{") else {
        return vec![];
    };
    typed(
        &owner.path,
        &owner.module,
        "field",
        text,
        &words[open + 1..],
    )
}

pub(super) fn locals(items: &[Symbol], text: &str, cursor: usize) -> Vec<Symbol> {
    let Some(owner) = items.iter().rev().find(|s| s.end <= cursor) else {
        return vec![];
    };
    if !matches!(owner.kind.as_str(), "fn" | "change" | "query" | "task") {
        return vec![];
    }
    let Ok(mut words) = modules::tokens(&text[owner.end..cursor], MAX_SOURCE_TOKENS) else {
        return vec![];
    };
    for token in &mut words {
        token.start += owner.end;
        token.end += owner.end;
    }
    let Some(open) = words.iter().position(|w| w.text == "(") else {
        return vec![];
    };
    let Some(body) = words.iter().position(|w| w.text == "{") else {
        return vec![];
    };
    if body <= open {
        return vec![];
    }
    let path = &owner.path;
    let module = &owner.module;
    let params = typed(path, module, "parameter", text, &words[open + 1..body]);
    let mut scopes = vec![params];
    let mut pending: Vec<(usize, Symbol)> = vec![];
    for i in body + 1..words.len() {
        match words[i].text.as_str() {
            "{" => scopes.push(vec![]),
            "}" => {
                scopes.pop();
                if scopes.is_empty() {
                    return vec![];
                }
            }
            "let" | "var" if words.get(i + 1).is_some_and(name) => {
                let Some(width) = words[i + 2..]
                    .iter()
                    .position(|t| matches!(t.text.as_str(), "=" | ";" | "{" | "}"))
                else {
                    break;
                };
                let end = i + 2 + width;
                if words[end].text == "=" {
                    let var = symbol(
                        path,
                        module,
                        "local",
                        text,
                        &words[i + 1],
                        words[end - 1].end,
                    );
                    pending.push((scopes.len(), var));
                }
            }
            ";" if pending.last().is_some_and(|p| p.0 == scopes.len()) => {
                let (_, var) = pending.pop().unwrap();
                scopes.last_mut().unwrap().push(var);
            }
            _ => {}
        }
    }
    let mut locals = BTreeMap::new();
    for item in scopes.into_iter().flatten() {
        locals.insert(item.name.clone(), item);
    }
    locals.into_values().collect()
}

pub(super) fn type_name<'a>(items: &'a [Symbol], name: &str) -> Option<&'a str> {
    let s = items.iter().find(|s| {
        s.name == name && matches!(s.kind.as_str(), "local" | "parameter" | "state" | "keep")
    })?;
    let (_, annotation) = s.signature.split_once(':')?;
    let ty = annotation.trim().split(['<', '=', ';']).next()?.trim();
    if ty.is_empty() || !ty.chars().all(|c| identifier(c) || c == '.') {
        return None;
    }
    Some(ty)
}
