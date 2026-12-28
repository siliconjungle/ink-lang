//! Optional source observations for diagnostics and the local reference debugger.
//! The compiler never consults these while admitting or executing a program.
//! Keys are interned by exact syntax, not a hash used as a claim of equality.
//! Locations are attached to occurrences, never to the interned keys themselves.
use crate::{
    analysis::children,
    core::{Expr, Program, Statement},
    LangResult,
};
use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub file: usize,
    pub start: usize,
    pub end: usize,
    /// This operation was introduced by the compiler. Highlight the written
    /// operation that produced it and keep the distinction visible to users.
    pub generated: bool,
}

#[derive(Clone, Copy)]
struct Point {
    key: usize,
    size: usize,
    // Transient equality test inside a single elaboration call. Never dereferenced.
    address: usize,
    span: Option<Span>,
}
type Tree = Vec<Point>;
type Key = (std::mem::Discriminant<Expr>, String, Vec<usize>);
#[derive(Default)]
struct Shapes {
    keys: HashMap<Key, usize>,
    visits: usize,
    bytes: usize,
}
impl Shapes {
    fn push(&mut self, e: &Expr, out: &mut Tree, depth: usize) -> Option<()> {
        self.visits += 1;
        if self.visits > 4_000_000 || self.keys.len() > 400_000 || depth > crate::nesting::limit(256) {
            return None;
        }
        let at = out.len();
        out.push(Point {
            key: 0,
            size: 0,
            address: std::ptr::from_ref(e) as usize,
            span: None,
        });
        let mut args = vec![];
        for child in children(e) {
            let start = out.len();
            self.push(child, out, depth + 1)?;
            args.push(out[start].key);
        }
        let label = match e {
            Expr::Num(n) | Expr::Double(n) => n.to_string(),
            Expr::Float(n) => n.to_string(),
            Expr::Bool(n) => n.to_string(),
            Expr::Var(n)
            | Expr::String(n)
            | Expr::Lambda(n, _)
            | Expr::Call(n, _)
            | Expr::Method(_, n, _)
            | Expr::Field(_, n)
            | Expr::Binary(n, ..) => n.clone(),
            Expr::Record(n, fields) => {
                serde_json::to_string(&(n, fields.iter().map(|(n, _)| n).collect::<Vec<_>>()))
                    .ok()?
            }
            Expr::Let(n, ty, ..) => serde_json::to_string(&(n, ty)).ok()?,
            Expr::Neg(_) | Expr::Unit | Expr::Try(_) => String::new(),
        };
        self.bytes = self.bytes.checked_add(label.len())?;
        if self.bytes > 64_000_000 {
            return None;
        }
        let next = self.keys.len();
        out[at].key = *self
            .keys
            .entry((std::mem::discriminant(e), label, args))
            .or_insert(next);
        out[at].size = out.len() - at;
        Some(())
    }
    fn tree(&mut self, e: &Expr) -> Option<Tree> {
        let mut out = vec![];
        self.push(e, &mut out, 0)?;
        Some(out)
    }
}

fn copy_spans(from: &[Point], to: &mut [Point]) {
    for (x, y) in from.iter().zip(to) {
        y.span = x.span;
    }
}

// Match whole subtrees first. Exact multiplicity and source order resolve
// repeated siblings. Never reassign a source site by textual similarity.
fn project(before: &[Point], after: &mut [Point]) {
    if before.is_empty() || after.is_empty() {
        return;
    }
    if before.len() == after.len() && before.iter().zip(after.iter()).all(|(x, y)| x.key == y.key) {
        copy_spans(before, after);
        return;
    }
    let mut from: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, p) in before.iter().enumerate() {
        from.entry(p.key).or_default().push(i);
    }
    let mut count = HashMap::<usize, usize>::new();
    for p in after.iter() {
        *count.entry(p.key).or_default() += 1;
    }
    let mut taken = HashMap::<usize, usize>::new();
    let mut covered = 0;
    for i in 0..after.len() {
        let key = after[i].key;
        let k = taken.entry(key).or_default();
        let occurrence = *k;
        *k += 1;
        if i < covered {
            continue;
        }
        let Some(sites) = from.get(&key) else {
            continue;
        };
        if sites.len() != count[&key] {
            continue;
        }
        let start = sites[occurrence];
        covered = i + after[i].size;
        copy_spans(
            &before[start..start + after[i].size],
            &mut after[i..covered],
        );
    }
}

// Each parser observation encloses precisely its previously parsed children.
// Parentheses are transparent. Implicit children have no invented token.
#[derive(Default)]
pub(crate) struct Written {
    shapes: Shapes,
    trees: Vec<Tree>,
    exhausted: bool,
}
impl Written {
    pub(crate) fn record(&mut self, e: &Expr, range: Range<usize>, negated: bool) {
        if self.exhausted {
            return;
        }
        let Some(mut tree) = self.shapes.tree(e) else {
            self.exhausted = true;
            return;
        };
        let cut = self
            .trees
            .partition_point(|t| t[0].span.is_none_or(|s| s.start < range.start));
        if self.trees.len() == cut + 1 && self.trees[cut][0].key == tree[0].key {
            return;
        }
        let inner = self.trees.drain(cut..).flatten().collect::<Vec<_>>();
        // The grammar lowers !e to e == false. Only the left operand is written.
        if negated
            && matches!(e,Expr::Binary(op,_,b) if op=="==" && **b==Expr::Bool(false))
            && !inner.is_empty()
            && inner[0].key == tree[1].key
            && inner.len() == tree[1].size
        {
            copy_spans(&inner, &mut tree[1..]);
        } else {
            project(&inner, &mut tree[1..]);
        }
        tree[0].span = Some(Span {
            file: 0,
            start: range.start,
            end: range.end,
            generated: false,
        });
        self.trees.push(tree);
    }
}

fn statements<'a>(block: &'a [Statement], out: &mut Vec<&'a Expr>) {
    for item in block {
        match item {
            Statement::Return(e)
            | Statement::Let(_, _, e)
            | Statement::Emit(_, e)
            | Statement::Expr(e) => out.push(e),
            Statement::If(e, y, n) => {
                out.push(e);
                statements(y, out);
                statements(n, out);
            }
        }
    }
}
pub(crate) fn bodies(p: &Program) -> impl Iterator<Item = (&str, Vec<&Expr>)> {
    p.functions
        .iter()
        .map(|f| (f.name.as_str(), vec![&f.body]))
        .chain(p.actions.iter().map(|a| {
            let mut values = vec![];
            statements(&a.body, &mut values);
            (a.name.as_str(), values)
        }))
        .chain(
            p.states
                .iter()
                .chain(&p.keeps)
                .map(|b| (b.name.as_str(), vec![&b.value])),
        )
}

/// An optional, bounded observation of a single parser invocation.
pub struct Parsed(pub(crate) Written);
#[derive(Default)]
pub struct Origins {
    shapes: Shapes,
    templates: BTreeMap<String, Tree>,
    lowered: BTreeMap<String, Tree>,
    bases: BTreeMap<String, String>,
    active: String,
    next: usize,
    frames: Vec<Frame>,
    failure: Option<(String, Option<Span>)>,
    exhausted: bool,
}

struct Frame {
    input: Tree,
    addresses: Option<HashMap<usize, usize>>,
    children: Tree,
}
impl Origins {
    // A value-state read becomes a table lookup and a default. An assignment
    // becomes put(0, value). Walk the two actual trees in lockstep so that the
    // introduced zeros and initializers cannot absorb user-written occurrences.
    pub(crate) fn after_cells(&mut self, raw: &Program, lowered: &Program) {
        if raw.states.is_empty() || self.exhausted {
            return;
        }
        fn align(a: &Expr, b: &Expr, source: &[Point], dest: &mut [Point]) -> Option<()> {
            let before = *source.first()?;
            let after = *dest.first()?;
            if before.key == after.key {
                copy_spans(source.get(..before.size)?, dest.get_mut(..after.size)?);
                return Some(());
            }
            dest[0].span = before.span;
            match (a, b) {
                (Expr::Var(name), Expr::Method(get, m, _))
                    if m == "unwrap_or"
                        && matches!(get.as_ref(),Expr::Method(root,method,_) if method=="get" && matches!(root.as_ref(),Expr::Var(n) if n==name)) =>
                {
                    Some(())
                }
                (Expr::Call(name, args), Expr::Method(_, method, values))
                    if name == "__ink_state_assign"
                        && method == "put"
                        && args.len() == 2
                        && values.len() == 2 =>
                {
                    let a_start = 1 + source.get(1)?.size;
                    let b_start = 1 + dest.get(1)?.size;
                    let b_start = b_start + dest.get(b_start)?.size;
                    align(
                        &args[1],
                        &values[1],
                        source.get(a_start..)?,
                        dest.get_mut(b_start..)?,
                    )
                }
                _ if std::mem::discriminant(a) == std::mem::discriminant(b) => {
                    let (left, right) = (children(a), children(b));
                    if left.len() != right.len() {
                        return None;
                    }
                    let (mut i, mut j) = (1, 1);
                    for (x, y) in left.into_iter().zip(right) {
                        align(x, y, source.get(i..)?, dest.get_mut(j..)?)?;
                        i += source[i].size;
                        j += dest[j].size;
                    }
                    Some(())
                }
                _ => None,
            }
        }
        let original = bodies(raw)
            .skip(raw.functions.len())
            .collect::<BTreeMap<_, _>>();
        for (name, roots) in bodies(lowered).skip(lowered.functions.len()) {
            let (Some(before), Some(source)) = (original.get(name), self.templates.get(name))
            else {
                continue;
            };
            if before.len() != roots.len() {
                continue;
            }
            let (mut updated, mut start) = (vec![], 0);
            for (&a, b) in before.iter().zip(roots) {
                let Some(head) = source.get(start) else { break };
                let Some(mut target) = self.shapes.tree(b) else {
                    self.exhausted = true;
                    return;
                };
                if align(a, b, &source[start..start + head.size], &mut target).is_none() {
                    break;
                }
                start += head.size;
                updated.extend(target);
            }
            if start == source.len() {
                self.templates.insert(name.into(), updated);
            }
        }
    }
    /// Attach parser ranges to the corresponding linked declaration by
    /// traversal order. Qualification renames nodes without reordering them.
    pub fn register(
        &mut self,
        parsed: Parsed,
        raw: &Program,
        linked: &Program,
        file: usize,
        declarations: &BTreeMap<String, Range<usize>>,
        map: impl Fn(usize) -> Option<usize>,
    ) -> LangResult<()> {
        let Written {
            mut shapes,
            trees,
            exhausted,
        } = parsed.0;
        let limit = "source observation budget exceeded";
        if exhausted {
            return Err(limit.into());
        }
        let mut by_offset = BTreeMap::new();
        for mut tree in trees {
            for p in &mut tree {
                p.span = p.span.and_then(|s| {
                    Some(Span {
                        file,
                        start: map(s.start)?,
                        end: map(s.end)?,
                        generated: false,
                    })
                });
            }
            if let Some(s) = tree[0].span {
                by_offset.insert(s.start, tree);
            }
        }
        for ((name, original), (bound, renamed)) in bodies(raw).zip(bodies(linked)) {
            let Some(scope) = declarations.get(name) else {
                continue;
            };
            let mut before = vec![];
            let mut after = vec![];
            for e in original {
                shapes.push(e, &mut before, 0).ok_or(limit)?;
            }
            for e in renamed {
                self.shapes.push(e, &mut after, 0).ok_or(limit)?;
            }
            if before.len() != after.len()
                || before.iter().zip(&after).any(|(a, b)| a.size != b.size)
            {
                return Err("source observation changed shape during linking".into());
            }
            let written = by_offset
                .range(scope.clone())
                .filter(|(_, t)| t[0].span.is_some_and(|s| s.end <= scope.end))
                .flat_map(|(_, t)| t.iter().copied())
                .collect::<Vec<_>>();
            project(&written, &mut before);
            copy_spans(&before, &mut after);
            for p in &mut after {
                p.address = 0;
            }
            self.templates.insert(bound.into(), after);
        }
        Ok(())
    }

    pub(crate) fn begin(&mut self, name: &str, base: &str) {
        self.active = name.into();
        self.next = 0;
        self.failure = Some((base.into(), None));
        self.bases.insert(name.into(), base.into());
        self.lowered.remove(name);
    }

    pub(crate) fn enter(&mut self, e: &Expr) {
        if self.exhausted {
            return;
        }
        let Some(mut input) = self.shapes.tree(e) else {
            self.exhausted = true;
            return;
        };
        let root = input[0];
        if let Some(parent) = self.frames.last() {
            // Addresses are only compared with this immediate, still active
            // call. A replacement at the same address must also match shape.
            let at = match &parent.addresses {
                None => parent.input.iter().position(|p| p.address == root.address),
                Some(addresses) => addresses.get(&root.address).copied(),
            };
            if let Some(i) = at.filter(|i| parent.input[*i].key == root.key) {
                copy_spans(&parent.input[i..i + root.size], &mut input);
            } else {
                project(&parent.input, &mut input);
                project(&parent.children, &mut input);
            }
            if input[0].span.is_none() {
                input[0].span = parent.input[0].span.map(|s| Span {
                    generated: true,
                    ..s
                });
            }
        } else if let Some(tree) = self
            .bases
            .get(&self.active)
            .and_then(|base| self.templates.get(base))
        {
            if let Some(head) = tree.get(self.next) {
                project(&tree[self.next..self.next + head.size], &mut input);
                self.next += head.size;
            }
        }
        if input[0].span.is_none()
            && (matches!(e, Expr::Let(..)) || matches!(e,Expr::Call(n,_) if n=="choose"))
        {
            input[0].span = input.get(1).and_then(|s| s.span).map(|s| Span {
                generated: true,
                ..s
            });
        }
        let addresses = (input.len() > 32).then(|| {
            input
                .iter()
                .enumerate()
                .map(|(i, p)| (p.address, i))
                .collect()
        });
        self.frames.push(Frame {
            addresses,
            input,
            children: vec![],
        });
    }
    pub(crate) fn leave(&mut self, e: &Expr, failed: bool) {
        if self.exhausted {
            return;
        }
        let Some(frame) = self.frames.pop() else {
            self.exhausted = true;
            return;
        };
        let span = frame.input[0].span;
        if failed {
            if let Some((_, site)) = &mut self.failure {
                if site.is_none() {
                    *site = span;
                }
            }
            return;
        }
        let Some(mut output) = self.shapes.tree(e) else {
            self.exhausted = true;
            return;
        };
        project(&frame.input, &mut output);
        project(&frame.children, &mut output);
        output[0].span = span.or(output[0].span);
        if let Some(parent) = self.frames.last_mut() {
            parent.children.extend(output);
        } else {
            self.lowered
                .entry(self.active.clone())
                .or_default()
                .extend(output);
        }
    }
    /// The most local observation on a failed elaboration. Callers still
    /// compare the independently produced error text before displaying it.
    pub fn failure(&self) -> Option<(&str, Option<Span>)> {
        if self.exhausted {
            return None;
        }
        self.failure.as_ref().map(|(n, s)| (n.as_str(), *s))
    }

    pub fn finish(mut self, p: &Program) -> LangResult<SourceMap> {
        let limit = "source observation budget exceeded";
        if self.exhausted {
            return Err(limit.into());
        }
        let mut sites = BTreeMap::new();
        for (name, roots) in bodies(p) {
            let mut tree = vec![];
            for e in roots {
                self.shapes.push(e, &mut tree, 0).ok_or(limit)?;
            }
            if let Some(lowered) = self.lowered.get(name) {
                project(lowered, &mut tree);
            }
            let mut spans = Vec::with_capacity(tree.len());
            let mut parents: Vec<(usize, Span)> = vec![];
            for (i, point) in tree.iter().enumerate() {
                while parents.last().is_some_and(|(end, _)| *end <= i) {
                    parents.pop();
                }
                if let Some(span) = point.span {
                    parents.push((i + point.size, span));
                }
                spans.push(point.span.or_else(|| {
                    parents.last().map(|(_, s)| Span {
                        generated: true,
                        ..*s
                    })
                }));
            }
            sites.insert(name.to_owned(), spans);
        }
        Ok(SourceMap {
            sites,
            bases: self.bases,
        })
    }
}

/// Indexed by declaration and preorder ordinal in the corresponding source
/// program. This table carries neither executable data nor admission authority.
pub struct SourceMap {
    sites: BTreeMap<String, Vec<Option<Span>>>,
    bases: BTreeMap<String, String>,
}
impl SourceMap {
    pub fn template<'a>(&'a self, name: &'a str) -> &'a str {
        self.bases.get(name).map_or(name, String::as_str)
    }
    pub fn get(&self, name: &str, index: usize) -> Option<Span> {
        self.sites.get(name)?.get(index).copied().flatten()
    }
    pub fn find(&self, program: &Program, name: &str, term: &Expr) -> Option<Span> {
        let (_, roots) = bodies(program).find(|(n, _)| *n == name)?;
        let mut index = 0;
        let mut result = None;
        for e in roots {
            crate::analysis::walk(e, |item| {
                if std::ptr::eq(term, item) {
                    result = self.get(name, index);
                }
                index += 1;
            });
        }
        result
    }
}
