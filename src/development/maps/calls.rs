//! Call sites need three separate witnesses. A direct call must occur exactly
//! once from this caller to this callee in the checked body, in its own source
//! with resolved qualifiers, and in this generated body. Never pair repeated
//! calls by order. Lowering is free to duplicate, inline and reorder them.
use super::*;
use crate::core::{Expr, Statement};

pub(super) struct Call {
    pub origin: Origin,
    pub length: usize,
}
pub(super) type Calls = BTreeMap<String, BTreeMap<String, Call>>;

fn expressions<'a>(body: &'a [Statement], out: &mut Vec<&'a Expr>) {
    for statement in body {
        match statement {
            Statement::Let(_, _, value)
            | Statement::Return(value)
            | Statement::Emit(_, value)
            | Statement::Expr(value) => out.push(value),
            Statement::If(test, yes, no) => {
                out.push(test);
                expressions(yes, out);
                expressions(no, out);
            }
        }
    }
}

pub(super) fn collect(
    files: &[SourceFile],
    origins: &BTreeMap<String, Origin>,
    module: &CheckedModule,
) -> LangResult<Calls> {
    let program = module.program();
    let mut bodies = BTreeMap::new();
    for f in &program.functions {
        bodies.insert(f.name.as_str(), vec![&f.body]);
    }
    for keep in &program.keeps {
        bodies.insert(keep.name.as_str(), vec![&keep.value]);
    }
    for action in &program.actions {
        expressions(
            &action.body,
            bodies.entry(action.name.as_str()).or_default(),
        );
    }
    let symbols: Vec<BTreeMap<_, _>> = files
        .iter()
        .map(|file| {
            file.declarations
                .iter()
                .map(|decl| (decl.name.as_str(), decl.linked.as_str()))
                .collect()
        })
        .collect();
    let mut calls = Calls::new();
    for (file, f) in files.iter().enumerate() {
        for (index, decl) in f.declarations.iter().enumerate() {
            let Some(caller) = origins.get(&decl.linked) else {
                continue;
            };
            let Some(roots) = bodies.get(decl.linked.as_str()) else {
                continue;
            };
            let mut counts = BTreeMap::new();
            for root in roots {
                crate::analysis::walk(root, |expr| {
                    if let Expr::Call(name, _) = expr {
                        if let Some((key, _)) = origins.get_key_value(name) {
                            *counts.entry(key.as_str()).or_insert(0usize) += 1;
                        }
                    }
                });
            }
            counts.retain(|_, n| *n == 1);
            if counts.is_empty() {
                continue;
            }
            let end = f
                .declarations
                .get(index + 1)
                .map_or(f.source.len(), |d| d.start);
            let text = &f.source[decl.start..end];
            let words = modules::tokens(text, crate::syntax::MAX_SOURCE_TOKENS)?;
            let mut seen = BTreeMap::new();
            // Begin after the declaration's own name. String literals and
            // comments can contain source-like text but are never candidates.
            for (i, pair) in words.windows(2).enumerate().skip(1) {
                if pair[1].text != "(" {
                    continue;
                }
                let owner = if words[i - 1].text == "." {
                    let Some(&owner) = i.checked_sub(2).and_then(|k| f.imports.get(&words[k].text))
                    else {
                        continue;
                    };
                    owner
                } else {
                    file
                };
                let Some(&target) = symbols
                    .get(owner)
                    .and_then(|m| m.get(pair[0].text.as_str()))
                else {
                    continue;
                };
                if counts.contains_key(target) {
                    seen.entry(target)
                        .and_modify(|previous| *previous = None)
                        .or_insert(Some(&pair[0]));
                }
            }
            let mut unique = seen
                .into_iter()
                .filter_map(|(name, token)| token.map(|token| (token, name)))
                .collect::<Vec<_>>();
            unique.sort_unstable_by_key(|(token, _)| token.start);
            let (mut at, mut line, mut column) = (0, caller.line, caller.column);
            for (token, name) in unique {
                let (dy, dx) = coords(&text[at..token.start], token.start - at);
                line += dy;
                column = if dy == 0 { column + dx } else { dx };
                at = token.start;
                let origin = Origin {
                    file,
                    name: origins[name].name.clone(),
                    kind: "call".into(),
                    line,
                    column,
                };
                calls.entry(decl.linked.clone()).or_default().insert(
                    name.into(),
                    Call {
                        origin,
                        length: token.text.encode_utf16().count(),
                    },
                );
            }
        }
    }
    Ok(calls)
}

/// Generated body positions or byte offsets and their exclusive widths.
#[derive(Default)]
pub(super) struct Body {
    hits: BTreeMap<String, Option<((usize, usize), usize)>>,
}

impl Body {
    pub fn record(&mut self, callee: &str, pos: (usize, usize), width: usize) {
        self.hits
            .entry(callee.into())
            .and_modify(|previous| *previous = None)
            .or_insert(Some((pos, width)));
    }
    pub fn finish(self, caller: &str, sites: &mut Sites) {
        for (linked, hit) in self.hits {
            if let Some((pos, width)) = hit {
                sites.entry(pos).or_insert_with(|| Site {
                    linked,
                    call: Some((caller.into(), width)),
                });
            }
        }
    }
}

pub(super) enum Language {
    Javascript,
    Rust,
}

impl Maps<'_> {
    /// Only recognize the emitted direct call forms in a known function body.
    /// Do not search strings or attach a later helper to the last declaration.
    pub(super) fn text_calls(&self, code: &str, language: Language, sites: &mut Sites) {
        if self.calls.is_empty() {
            return;
        }
        let mut active: Option<(String, usize, Body)> = None;
        'lines: for (line, text) in code.lines().enumerate() {
            let trimmed = text.trim_start();
            if let Some(site) = sites.get(&(line, text.len() - trimmed.len())) {
                active = None;
                if self.calls.contains_key(&site.linked)
                    && (!matches!(language, Language::Javascript)
                        || trimmed.starts_with("function __fn")
                        || trimmed.starts_with("function __action"))
                {
                    active = Some((site.linked.clone(), 0, Body::default()));
                }
            }
            let Some((caller, depth, body)) = &mut active else {
                continue;
            };
            let targets = &self.calls[caller];
            let Ok(tokens) = modules::tokens(text, crate::syntax::MAX_SOURCE_TOKENS) else {
                active = None;
                continue;
            };
            let (mut at, mut column) = (0, 0);
            for (i, token) in tokens.iter().enumerate() {
                let word = token.text.as_str();
                match word {
                    "{" => *depth += 1,
                    "}" if *depth > 1 => *depth -= 1,
                    "}" if *depth == 1 => {
                        std::mem::take(body).finish(caller, sites);
                        active = None;
                        continue 'lines;
                    }
                    // The common lexer covers the generated double-quoted
                    // literals. Decline unfamiliar literal syntax.
                    "'" | "`" | "}" | "#" => {
                        active = None;
                        continue 'lines;
                    }
                    _ if *depth == 0 || tokens.get(i + 1).is_none_or(|t| t.text != "(") => continue,
                    _ => {
                        let name = match language {
                            Language::Javascript if i == 0 || tokens[i - 1].text != "." => word
                                .strip_prefix("__fn")
                                .and_then(|n| n.parse::<usize>().ok())
                                .and_then(|n| self.functions.get(n))
                                .map(String::as_str),
                            Language::Rust
                                if i >= 2
                                    && tokens[i - 2].text == "self"
                                    && tokens[i - 1].text == "." =>
                            {
                                rust_name(word)
                            }
                            _ => None,
                        };
                        if let Some(target) = name.filter(|n| targets.contains_key(*n)) {
                            column += text[at..token.start].encode_utf16().count();
                            at = token.start;
                            body.record(target, (line, column), word.len());
                        }
                    }
                }
            }
        }
    }
}
