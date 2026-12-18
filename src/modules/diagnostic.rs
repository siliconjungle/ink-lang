//! Failure-path source recovery. No checker outcome or
//! executable data is changed by the presence or absence of a span.
use super::*;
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

// Recreate the exact text the parser saw, including qualified references.
// Reverse only this file's local mangling. A transformed expression with
// ambiguous multiplicity is left at its declaration instead of guessing.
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
    if let Some(failure) = ink_core::diagnostics::locate(program, error) {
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
            return Some(Location {
                node,
                declaration,
                term: range(loader, index, decl, &failure),
            });
        }
    }
    function_error_origin(loader, program, error).map(|(node, declaration)| Location {
        node,
        declaration,
        term: None,
    })
}
