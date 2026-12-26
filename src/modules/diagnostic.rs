//! Failure-path source recovery. No checker outcome or
//! executable data is changed by the presence or absence of a span.
use super::*;
use ink_core::origins::{Origins, SourceMap, Span};
use std::ops::Range;

pub(super) struct Location<'a> {
    node: &'a Node,
    declaration: usize,
    term: Option<Range<usize>>,
}

fn coords(text: &str, offset: usize) -> (usize, usize) {
    let before = &text[..offset];
    (
        before.bytes().filter(|b| *b == b'\n').count() + 1,
        before.rsplit('\n').next().unwrap_or("").chars().count() + 1,
    )
}
impl Location<'_> {
    pub(super) fn format(self, message: &str) -> String {
        let Some(span) = self.term else {
            return positioned_diagnostic(self.node, self.declaration, message);
        };
        let text = self.node.original.as_deref().unwrap_or(&self.node.text);
        let path = self.node.path.display();
        let (line, col) = coords(text, span.start);
        let (end_line, end_col) = coords(text, span.end);
        let (decl_line, decl_col) = coords(text, self.declaration);
        let excerpt = text[span.start..]
            .split('\n')
            .next()
            .unwrap_or("")
            .trim_end_matches('\r');
        let declaration = text[self.declaration..]
            .split('\n')
            .next()
            .unwrap_or("")
            .trim_end_matches('\r');
        format!("{path}:{line}:{col}-{end_line}:{end_col}: {message}\n  {excerpt}\n  declared at {path}:{decl_line}:{decl_col}: {declaration}")
    }
}

// Fast path for simple, untransformed expressions.
fn range(
    loader: &Loader,
    index: usize,
    decl: &Declaration,
    failure: &ink_core::diagnostics::Failure<'_>,
) -> Option<Range<usize>> {
    let node = &loader.nodes[index];
    let stop = node
        .declarations
        .iter()
        .filter(|d| d.start > decl.start)
        .map(|d| d.start)
        .min()
        .unwrap_or(node.text.len());
    let reversed = loader.linked[index]
        .iter()
        .map(|(name, linked)| (linked.clone(), name.clone()))
        .collect();
    let mut needle = failure.term.clone();
    expr(&mut needle, &reversed, &BTreeSet::new(), &BTreeSet::new()).ok()?;
    let Expanded {
        text,
        imports,
        mapping,
        ..
    } = loader.expand(index).ok()?;
    let source = node.original.as_deref().unwrap_or(&node.text);
    let ranges = expression_ranges(&text, imports, needle)
        .ok()?
        .into_iter()
        .filter_map(|span| {
            let from = original_byte(&mapping, span.start)?;
            let to = original_byte(&mapping, span.end)?;
            (decl.end <= from
                && from < to
                && to <= stop
                && source.is_char_boundary(from)
                && source.is_char_boundary(to))
            .then_some(from..to)
        })
        .collect::<Vec<_>>();
    if ranges.len() != failure.count {
        return None;
    }
    ranges.get(failure.occurrence).cloned()
}

pub(super) fn locate<'a>(
    loader: &'a Loader,
    program: &Program,
    error: &str,
) -> Option<Location<'a>> {
    // Function-body admission runs after type checking. Its resource
    // limits identify a declaration, but have no individual term span.
    // Admission can report several over-deep functions. Anchor the diagnostic
    // to its first declaration, retaining all the other names in the message.
    if let Some((reason, name)) = error.lines().next().and_then(|s| s.rsplit_once(" in function ")) {
        if reason.starts_with("executable core ") {
            if let Some(site) = location(loader, name, None) {
                return Some(site);
            }
        }
    }
    // A reserved function fails before expression checking. Point at the
    // declared name, not a call to the same built-in in a different body.
    if let Some((name, _)) = error
        .strip_prefix("reserved function name '")
        .and_then(|rest| rest.split_once('\''))
    {
        if program.functions.iter().any(|f| f.name == name) {
            for (index, node) in loader.nodes.iter().enumerate() {
                if let Some(decl) = node.declarations.iter().find(|d| {
                    d.kind == "fn" && loader.linked[index].get(&d.name).is_some_and(|n| n == name)
                }) {
                    return location(
                        loader,
                        name,
                        Some(Span {
                            file: index,
                            start: decl.start,
                            end: decl.end,
                            generated: false,
                        }),
                    );
                }
            }
        }
    }
    if let Some(failure) = ink_core::diagnostics::locate(program, error) {
        let mut fallback = None;
        for (index, node) in loader.nodes.iter().enumerate() {
            let Some(decl) = node.declarations.iter().find(|d| {
                loader.linked[index]
                    .get(&d.name)
                    .is_some_and(|name| name == failure.declaration)
            }) else {
                continue;
            };
            let declaration = node
                .tokens
                .windows(2)
                .find(|pair| pair[1].start == decl.start)
                .map_or(decl.start, |pair| pair[0].start);
            let location = Location {
                node,
                declaration,
                term: range(loader, index, decl, &failure),
            };
            if location.term.is_some() {
                return Some(location);
            }
            fallback = Some(location);
            break;
        }
        if loader.limits == ModuleLimits::DEVELOPMENT {
            if let Ok(map) = replay(loader, program) {
                let name = map.template(failure.declaration);
                let span = map.find(program, failure.declaration, failure.term);
                if let Some(site) = location(loader, name, span) {
                    return Some(site);
                }
            }
        }
        if fallback.is_some() {
            return fallback;
        }
    }
    function_error_origin(loader, program, error).map(|(node, declaration)| Location {
        node,
        declaration,
        term: None,
    })
}

fn location<'a>(loader: &'a Loader, name: &str, span: Option<Span>) -> Option<Location<'a>> {
    for (i, node) in loader.nodes.iter().enumerate() {
        let Some(decl) = node
            .declarations
            .iter()
            .find(|d| loader.linked[i].get(&d.name).is_some_and(|n| n == name))
        else {
            continue;
        };
        let declaration = node
            .tokens
            .windows(2)
            .find(|w| w[1].start == decl.start)
            .map_or(decl.start, |w| w[0].start);
        let source = node.original.as_deref().unwrap_or(&node.text);
        let term = span.and_then(|s| {
            (s.file == i && s.start < s.end && source.get(s.start..s.end).is_some())
                .then_some(s.start..s.end)
        });
        return Some(Location {
            node,
            declaration,
            term,
        });
    }
    None
}

pub(super) fn elaboration<'a>(loader: &'a Loader, message: &str) -> Option<Location<'a>> {
    if loader.limits != ModuleLimits::DEVELOPMENT {
        return None;
    }
    let mut origins = Origins::default();
    let surface = assemble_surface(loader, Some(&mut origins)).ok()?;
    if surface.elaborate_observed(&mut origins).err().as_deref() != Some(message) {
        return None;
    }
    let (declaration, span) = origins.failure()?;
    location(loader, declaration, span)
}

fn replay(loader: &Loader, program: &Program) -> LangResult<SourceMap> {
    let mut origins = Origins::default();
    let surface = assemble_surface(loader, Some(&mut origins))?;
    let observed = surface.elaborate_observed(&mut origins)?;
    if serde_json::to_vec(&observed).map_err(|e| e.to_string())?
        != serde_json::to_vec(program).map_err(|e| e.to_string())?
    {
        return Err("source observations disagree with compiled program".into());
    }
    origins.finish(program)
}

// Reconstruct import edges from the successfully loaded immutable buffers.
// Never reopen paths (an edit on disk might already have changed the source).
#[cfg(not(target_arch = "wasm32"))]
impl Loaded {
    pub fn source_map(&self) -> LangResult<SourceMap> {
        if self.files.is_empty() {
            return Err("missing source buffers".into());
        }
        let mut loader = new_loader(&FileSources, ModuleLimits::DEVELOPMENT, None);
        for (index, file) in self.files.iter().enumerate() {
            let mut node = header(file.path.clone(), file.source.clone(), loader.limits.tokens)?;
            node.module = file.module.clone();
            for import in &node.imports {
                let dep = *file
                    .imports
                    .get(&import.alias)
                    .filter(|&&i| i < self.files.len())
                    .ok_or("missing debug import")?;
                node.deps.push(dep);
            }
            loader.linked.push(names(&node, index == 0));
            loader.nodes.push(node);
        }
        loader.reserve_names();
        replay(&loader, &self.program)
    }
}

pub(super) fn format(loader: &Loader, site: Option<Location>, mut e: String) -> String {
    for (node, symbols) in loader.nodes.iter().zip(&loader.linked).skip(1) {
        for (original, linked) in symbols {
            if e.contains(linked) {
                e = e.replace(linked, &format!("{}.{}", node.module, original));
            }
        }
    }
    site.map(|origin| origin.format(&e))
        .unwrap_or_else(|| format!("{}: {e}", loader.nodes[0].path.display()))
}
