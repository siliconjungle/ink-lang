//! Deterministic source linking. It produces ordinary checked core IR, not new authority.
use ink_core::{check, syntax::*, LangResult};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};
/// Resource policy for a single compilation. Permissions are separate from limits.
/// Hosts may lower these ceilings; neither a manifest nor imported code can raise them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ModuleLimits {
    pub files: usize,
    pub file_bytes: usize,
    pub total_bytes: usize,
    pub tokens: usize,
}

impl ModuleLimits {
    pub const DEVELOPMENT: Self = Self {
        files: 32_768,
        file_bytes: 64_000_000,
        total_bytes: 512_000_000,
        tokens: 32_000_000,
    };
    pub const RESTRICTED: Self = Self {
        files: 128,
        file_bytes: 1_000_000,
        total_bytes: 4_000_000,
        tokens: 300_000,
    };
}

impl Default for ModuleLimits {
    fn default() -> Self {
        Self::DEVELOPMENT
    }
}

/// The host supplies an immutable source view or its own filesystem resolution.
/// Standard modules always come from the compiler. A provider never grants
/// type, effect, termination or optimisation authority.
pub trait Sources {
    fn sealed(&self) -> bool {
        false
    }
    fn resolve(&self, from: Option<&Path>, import: &Path) -> LangResult<PathBuf>;
    fn read(&self, path: &Path, limit: usize) -> LangResult<String>;
    fn identity(&self, _path: &Path, module: &str) -> LangResult<String> {
        Ok(module.to_owned())
    }
    fn allow(&self, _from: &Path, _target: &Path, _name: &str) -> bool {
        true
    }
}

pub struct FileSources;
impl Sources for FileSources {
    fn resolve(&self, from: Option<&Path>, import: &Path) -> LangResult<PathBuf> {
        let path = from
            .and_then(Path::parent)
            .unwrap_or(Path::new(""))
            .join(import);
        fs::canonicalize(&path).map_err(|e| format!("{}: {e}", path.display()))
    }
    fn read(&self, path: &Path, limit: usize) -> LangResult<String> {
        let mut bytes = vec![];
        fs::File::open(path)
            .and_then(|f| {
                f.take((limit as u64).saturating_add(1))
                    .read_to_end(&mut bytes)
            })
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if bytes.len() > limit {
            return Err(format!(
                "{}: module source size limit exceeded ({limit} bytes available)",
                path.display()
            ));
        }
        String::from_utf8(bytes).map_err(|_| format!("{}: source must be UTF-8", path.display()))
    }
}

#[derive(Clone, Debug)]
pub struct SourceFile {
    pub declarations: Vec<Declaration>,
    /// Import aliases resolved to indexes in the same Loaded::files. A map
    /// consumer never has to guess a module from a relative file name.
    #[cfg(not(target_arch = "wasm32"))]
    pub imports: BTreeMap<String, usize>,
    /// Byte ranges of graphics blocks in the unmasked input.
    #[cfg(not(target_arch = "wasm32"))]
    pub graphics_blocks: Vec<std::ops::Range<usize>>,
    pub path: PathBuf,
    pub module: String,
    pub sha256: String,
    /// Exact UTF-8 bytes consumed by this load, including embedded standard modules.
    pub source: String,
}
/// Byte positions in the original UTF-8 input, prior to qualification.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Declaration {
    pub kind: String,
    pub name: String,
    pub linked: String,
    pub start: usize,
    pub end: usize,
}
pub struct Loaded {
    #[cfg(not(target_arch = "wasm32"))]
    pub graphics: Option<crate::graphics::Program>,
    pub package_exports: Option<BTreeSet<String>>,
    /// Authored cell roots. Their one-key executable table is private to lowering.
    pub value_states: BTreeSet<String>,
    pub program: Program,
    pub files: Vec<SourceFile>,
    pub type_names: SourceTypeNames,
}

/// Source spellings of nominal types that survive elaboration. These names are
/// for host bindings and do not affect executable core identity.
#[derive(Default)]
pub struct SourceTypeNames {
    modules: BTreeMap<String, SourceTypeNames>,
    types: BTreeMap<String, String>,
}

impl SourceTypeNames {
    /// Resolve an authored module path after linking. A type may have a
    /// different identifier in the executable than in its declaring module.
    pub(crate) fn resolve(&self, path: &str) -> Option<&str> {
        let (module, name) = path.rsplit_once('.')?;
        let namespace = module
            .split('.')
            .try_fold(self, |ns, part| ns.modules.get(part))?;
        namespace.types.get(name).map(String::as_str)
    }

    fn insert(&mut self, module: &str, name: String, linked: String) {
        let mut namespace = self;
        for part in module.split('.') {
            namespace = namespace.modules.entry(part.to_owned()).or_default();
        }
        namespace.types.insert(name, linked);
    }

    /// Re-export generated Rust types under their original module paths.
    /// Check membership again because a selected program may elide a type.
    pub fn rust_exports(&self, program: &Program) -> String {
        fn emit(names: &SourceTypeNames, program: &Program, code: &mut String) {
            use std::fmt::Write;
            for (name, linked) in &names.types {
                if has_nominal_type(program, linked) {
                    writeln!(code, "pub use crate::l_{linked} as l_{name};").unwrap();
                }
            }
            for (name, child) in &names.modules {
                writeln!(code, "pub mod m_{name} {{").unwrap();
                emit(child, program, code);
                code.push_str("}\n");
            }
        }
        if self.modules.is_empty() {
            return String::new();
        }
        let mut code = String::from("\n#[allow(non_snake_case)]\npub mod ink_types {\n");
        emit(self, program, &mut code);
        code.push_str("}\n");
        code
    }
}

fn has_nominal_type(program: &Program, name: &str) -> bool {
    program.records.contains_key(name)
        || program.enums.contains_key(name)
        || program.ids.iter().any(|id| id == name)
}
#[derive(Clone)]
pub(crate) struct Token {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) text: String,
}
// Only dependency headers and qualified names are recognized here; the core parser
// owns the language grammar. Strings/comments are preserved verbatim.
pub(crate) fn tokens(s: &str, limit: usize) -> LangResult<Vec<Token>> {
    let bytes = s.as_bytes();
    let mut i = 0;
    let mut out = vec![];
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if s[i..].starts_with("/*") {
            let length = s[i + 2..]
                .find("*/")
                .ok_or_else(|| format!("unclosed comment at byte {i}"))?;
            i += length + 4;
            continue;
        }
        if s[i..].starts_with("//") {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if out.len() >= limit {
            return Err(format!("module token limit exceeded at byte {i}"));
        }
        let start = i;
        if bytes[i] == b'"' {
            i += 1;
            let mut ended = false;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 1;
                    if i < bytes.len() {
                        i += 1;
                    }
                } else if bytes[i] == b'"' {
                    i += 1;
                    ended = true;
                    break;
                } else {
                    i += 1;
                }
            }
            if !ended {
                return Err("unterminated import/source string".into());
            }
        } else if bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' {
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
        } else {
            let ch = s[i..].chars().next().unwrap();
            i += ch.len_utf8();
        }
        out.push(Token {
            start,
            end: i,
            text: s[start..i].into(),
        });
    }
    Ok(out)
}
fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .enumerate()
            .all(|(i, b)| b.is_ascii_alphabetic() || b == b'_' || (i > 0 && b.is_ascii_digit()))
}
#[derive(Clone)]
struct Import {
    path: String,
    alias: String,
    start: usize,
    end: usize,
}
#[derive(Clone)]
struct Node {
    original: Option<String>,
    graphics: Vec<std::ops::Range<usize>>,
    token_count: usize,
    path: PathBuf,
    text: String,
    module: String,
    imports: Vec<Import>,
    deps: Vec<usize>,
    tokens: std::sync::Arc<[Token]>,
    exports: BTreeSet<String>,
    private_states: BTreeSet<String>,
    records: BTreeSet<String>,
    has_abstract_records: bool,
    declarations: Vec<Declaration>,
}
fn header(path: PathBuf, text: String, token_limit: usize) -> LangResult<Node> {
    let mut ts = tokens(&text, token_limit.min(MAX_SOURCE_TOKENS))?;
    let token_count = ts.len();
    let mut graphics = Vec::new();
    let mut nesting = 0i64;
    let mut open = None;
    for (index, t) in ts.iter().enumerate() {
        match t.text.as_str() {
            "{" => {
                if nesting == 0
                    && index > 0
                    && ts[index - 1].text == "graphics"
                    && index > 1
                    && matches!(ts[index - 2].text.as_str(), ";" | "}")
                {
                    open = Some(index - 1);
                }
                nesting += 1;
            }
            "}" => {
                nesting -= 1;
                if nesting == 0 {
                    if let Some(first) = open.take() {
                        graphics.push(ts[first].start..t.end);
                    }
                }
            }
            _ => {}
        }
    }
    if open.is_some() {
        return Err("unclosed graphics region".into());
    }
    let (text, original) = if graphics.is_empty() {
        (text, None)
    } else {
        let mut bytes = text.as_bytes().to_owned();
        for span in &graphics {
            for b in &mut bytes[span.clone()] {
                if *b != b'\n' && *b != b'\r' {
                    *b = b' ';
                }
            }
        }
        let mut regions = graphics.iter().peekable();
        ts.retain(|token| {
            while regions.peek().is_some_and(|span| token.start >= span.end) {
                regions.next();
            }
            !regions
                .peek()
                .is_some_and(|span| span.contains(&token.start))
        });
        (
            String::from_utf8(bytes).map_err(|e| e.to_string())?,
            Some(text),
        )
    };
    let mut at = 0;
    if ts.first().map(|t| t.text.as_str()) != Some("module") {
        return Err("expected module declaration".into());
    }
    at += 1;
    let mut parts = vec![];
    loop {
        let name = ts.get(at).ok_or("incomplete module declaration")?;
        if !identifier(&name.text) {
            return Err("invalid module name".into());
        }
        parts.push(name.text.clone());
        at += 1;
        if ts.get(at).is_some_and(|t| t.text == ".") {
            at += 1;
        } else {
            break;
        }
    }
    if ts.get(at).map(|t| t.text.as_str()) != Some(";") {
        return Err("expected ; after module declaration".into());
    }
    at += 1;
    let module = parts.join(".");
    let mut imports = vec![];
    let mut aliases = BTreeSet::new();
    while ts.get(at).is_some_and(|t| t.text == "import") {
        let start = ts[at].start;
        at += 1;
        let target = ts.get(at).ok_or("expected quoted import path")?;
        let target: String =
            serde_json::from_str(&target.text).map_err(|_| "expected quoted import path")?;
        at += 1;
        if target.is_empty() || target.contains('\0') {
            return Err("invalid import path".into());
        }
        if ts.get(at).map(|t| t.text.as_str()) != Some("as") {
            return Err(
                "import requires an explicit namespace: import \"path.ink\" as name;".into(),
            );
        }
        at += 1;
        let alias = ts.get(at).ok_or("expected import namespace")?.text.clone();
        at += 1;
        if !identifier(&alias) || !aliases.insert(alias.clone()) {
            return Err("invalid or duplicate import namespace".into());
        }
        if ts.get(at).map(|t| t.text.as_str()) != Some(";") {
            return Err("expected ; after import".into());
        }
        let end = ts[at].end;
        at += 1;
        imports.push(Import {
            path: target,
            alias,
            start,
            end,
        });
    }
    let private_states = ts
        .windows(3)
        .filter(|w| w[0].text == "private" && w[1].text == "state")
        .map(|w| w[2].text.clone())
        .chain(
            ts.windows(4)
                .filter(|w| {
                    w[0].text == "private" && w[1].text == "trainable" && w[2].text == "state"
                })
                .map(|w| w[3].text.clone()),
        )
        .collect();
    let mut exports = BTreeSet::new();
    let mut records = BTreeSet::new();
    let mut depth = 0i32;
    let mut declaration_start = true;
    let mut declarations = BTreeSet::new();
    let mut locations = Vec::new();
    let mut has_abstract_records = false;
    for pair in ts[at..].windows(2) {
        if depth == 0 && declaration_start && pair[0].text == "abstract" {
            has_abstract_records = true;
        }
        if depth == 0
            && declaration_start
            && [
                "fn",
                "record",
                "enum",
                "id",
                "type",
                "state",
                "keep",
                "event",
                "change",
                "query",
                "rule",
                "implementation",
            ]
            .contains(&pair[0].text.as_str())
        {
            if !identifier(&pair[1].text)
                || !declarations.insert((pair[0].text.clone(), pair[1].text.clone()))
            {
                return Err(format!("duplicate or invalid declaration {}", pair[1].text));
            }
            locations.push(Declaration {
                kind: pair[0].text.clone(),
                name: pair[1].text.clone(),
                linked: String::new(),
                start: pair[1].start,
                end: pair[1].end,
            });
            exports.insert(pair[1].text.clone());
            declaration_start = false;
            if pair[0].text == "record" || pair[0].text == "type" {
                records.insert(pair[1].text.clone());
            }
        }
        match pair[0].text.as_str() {
            "{" | "(" | "[" => depth += 1,
            "}" | ")" | "]" => {
                depth -= 1;
                if pair[0].text == "}" && depth == 0 {
                    declaration_start = true;
                }
            }
            ";" if depth == 0 => declaration_start = true,
            _ => {}
        }
    }
    if exports.iter().any(|n| aliases.contains(n)) {
        return Err("import namespace conflicts with a declaration".into());
    }
    Ok(Node {
        original,
        graphics,
        token_count,
        path,
        text,
        module,
        imports,
        deps: vec![],
        tokens: ts.into(),
        exports,
        private_states,
        records,
        has_abstract_records,
        declarations: locations,
    })
}
fn names(node: &Node, root: bool) -> BTreeMap<String, String> {
    node.exports
        .iter()
        .map(|n| {
            let linked = if root {
                n.clone()
            } else {
                let mut hash = Sha256::new();
                hash.update((node.module.len() as u64).to_le_bytes());
                hash.update(node.module.as_bytes());
                hash.update(n.as_bytes());
                format!("ink_m{:x}", hash.finalize())
            };
            (n.clone(), linked)
        })
        .collect()
}
fn ty(t: &mut Type, names: &BTreeMap<String, String>) {
    match t {
        Type::Named(n) => {
            if let Some(value) = names.get(n) {
                *n = value.clone();
            }
        }
        Type::List(x) | Type::Buffer(x) | Type::Option(x) | Type::Vector(x, _) => ty(x, names),
        Type::Result(a, b) | Type::Table(a, b) | Type::Map(a, b) => {
            ty(a, names);
            ty(b, names);
        }
        _ => {}
    }
}
fn renamed(n: &mut String, names: &BTreeMap<String, String>) {
    if let Some(value) = names.get(n) {
        *n = value.clone();
    }
}
fn expr(
    e: &mut Expr,
    names: &BTreeMap<String, String>,
    locals: &BTreeSet<String>,
) {
    match e {
        Expr::Var(n) => {
            if !locals.contains(n) {
                renamed(n, names);
            }
        }
        Expr::Call(n, args) => {
            if !locals.contains(n) {
                renamed(n, names);
            }
            for a in args {
                expr(a, names, locals);
            }
        }
        Expr::Record(n, fields) => {
            renamed(n, names);
            for (_, v) in fields {
                expr(v, names, locals);
            }
        }
        Expr::Let(n, t, a, b) => {
            if let Some(t) = t {
                ty(t, names);
            }
            expr(a, names, locals);
            let mut scope = locals.clone();
            scope.insert(n.clone());
            expr(b, names, &scope);
        }
        Expr::Lambda(n, b) => {
            let mut scope = locals.clone();
            scope.insert(n.clone());
            expr(b, names, &scope);
        }
        Expr::Binary(_, a, b) => {
            expr(a, names, locals);
            expr(b, names, locals);
        }
        Expr::Method(x, _, args) => {
            expr(x, names, locals);
            for a in args {
                expr(a, names, locals);
            }
        }
        Expr::Neg(x) | Expr::Try(x) | Expr::Field(x, _) => expr(x, names, locals),
        _ => {}
    }
}
fn params(
    ps: &mut [(String, Type)],
    names: &BTreeMap<String, String>,
) -> BTreeSet<String> {
    let mut locals = BTreeSet::new();
    for (n, t) in ps {
        locals.insert(n.clone());
        ty(t, names);
    }
    locals
}
fn statements(
    ss: &mut [Statement],
    names: &BTreeMap<String, String>,
    mut locals: BTreeSet<String>,
) {
    for s in ss {
        match s {
            Statement::Let(n, t, e) => {
                if let Some(t) = t {
                    ty(t, names);
                }
                expr(e, names, &locals);
                locals.insert(n.clone());
            }
            Statement::Return(e) | Statement::Expr(e) => expr(e, names, &locals),
            Statement::Emit(n, e) => {
                renamed(n, names);
                expr(e, names, &locals);
            }
            Statement::If(c, a, b) => {
                expr(c, names, &locals);
                statements(a, names, locals.clone());
                statements(b, names, locals.clone());
            }
        }
    }
}
fn link(
    mut p: Program,
    names: &BTreeMap<String, String>,
) -> LangResult<Program> {
    for n in &mut p.ids {
        renamed(n, names);
    }
    p.records = p
        .records
        .into_iter()
        .map(|(mut n, mut fs)| {
            renamed(&mut n, names);
            for (_, t) in &mut fs {
                ty(t, names);
            }
            (n, fs)
        })
        .collect();
    p.enums = p
        .enums
        .into_iter()
        .map(|(mut n, fs)| {
            renamed(&mut n, names);
            (n, fs)
        })
        .collect();
    p.events = p
        .events
        .into_iter()
        .map(|(mut n, mut t)| {
            renamed(&mut n, names);
            ty(&mut t, names);
            (n, t)
        })
        .collect();
    for b in p.states.iter_mut().chain(&mut p.keeps) {
        renamed(&mut b.name, names);
        ty(&mut b.ty, names);
        expr(&mut b.value, names, &BTreeSet::new());
    }
    let measures = std::mem::take(&mut p.termination.measures);
    for (mut name, mut measure) in measures {
        let f = p
            .functions
            .iter()
            .find(|f| f.name == name)
            .ok_or("termination function missing during linking")?;
        let locals = f.params.iter().map(|(n, _)| n.clone()).collect();
        renamed(&mut name, names);
        expr(&mut measure, names, &locals);
        p.termination.measures.insert(name, measure);
    }
    for f in &mut p.functions {
        renamed(&mut f.name, names);
        let locals = params(&mut f.params, names);
        ty(&mut f.result, names);
        expr(&mut f.body, names, &locals);
    }
    for a in &mut p.actions {
        renamed(&mut a.name, names);
        let locals = params(&mut a.params, names);
        ty(&mut a.result, names);
        for n in a.reads.iter_mut().chain(&mut a.writes).chain(&mut a.emits) {
            renamed(n, names);
        }
        statements(&mut a.body, names, locals);
    }
    for r in &mut p.rules {
        renamed(&mut r.name, names);
        let locals = params(&mut r.params, names);
        expr(&mut r.from, names, &locals);
        expr(&mut r.to, names, &locals);
    }
    for spec in &mut p.contracts.specifications {
        renamed(&mut spec.name, names);
        let mut locals = params(&mut spec.params, names);
        ty(&mut spec.result, names);
        for n in spec
            .reads
            .iter_mut()
            .chain(&mut spec.writes)
            .chain(&mut spec.emits)
        {
            renamed(n, names);
        }
        for e in &mut spec.requires {
            expr(e, names, &locals);
        }
        locals.insert("result".into());
        for e in &mut spec.ensures {
            expr(e, names, &locals);
        }
    }
    let invariants = std::mem::take(&mut p.contracts.value_invariants);
    for (mut name, mut predicate) in invariants {
        renamed(&mut name, names);
        expr(
            &mut predicate,
            names,
            &BTreeSet::from(["value".into()]),
        );
        p.contracts.value_invariants.insert(name, predicate);
    }
    for imp in &mut p.contracts.implementations {
        renamed(&mut imp.name, names);
        renamed(&mut imp.specification, names);
    }
    for e in &mut p.contracts.invariants {
        expr(e, names, &BTreeSet::new());
    }
    for n in &mut p.contracts.private_states {
        renamed(n, names);
    }
    for n in p
        .contracts
        .learning
        .trainable
        .iter_mut()
        .chain(&mut p.contracts.learning.adaptive)
        .chain(&mut p.contracts.learning.learn)
    {
        renamed(n, names);
    }
    Ok(p)
}
#[path = "standard.rs"]
mod standard_catalog;
pub use self::standard_catalog::STANDARD;

pub fn standard(name: &str) -> Option<&'static str> {
    STANDARD
        .iter()
        .find_map(|(key, text)| (*key == name).then_some(*text))
}

/// Editor sessions repeat all source reads, authorization, linking and
/// elaboration. Syntax alone cannot witness a type. Only read_checked retains
/// the last immutable executable for structural reuse inside core.
#[derive(Default)]
pub struct Incremental {
    cache: std::cell::RefCell<ParseCache>,
    previous: Option<std::sync::Arc<ink_core::core::CheckedModule>>,
}
#[derive(Debug, Copy, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Reuse {
    pub lexed: usize,
    pub reused_headers: usize,
    pub parsed: usize,
    pub reused_syntax: usize,
    pub inferred_bodies: usize,
    pub reused_bodies: usize,
}
#[derive(Default)]
struct ParseCache {
    seen: BTreeSet<PathBuf>,
    headers: BTreeMap<PathBuf, Node>,
    syntax: BTreeMap<PathBuf, (String, BTreeSet<String>, SurfaceProgram)>,
    stats: Reuse,
}
impl Incremental {
    pub fn stats(&self) -> Reuse {
        self.cache.borrow().stats
    }
    pub fn read(
        &mut self,
        path: impl AsRef<Path>,
        sources: &dyn Sources,
        limits: ModuleLimits,
    ) -> LangResult<Loaded> {
        self.assemble(path.as_ref(), sources, limits, &mut check::check)
    }
    /// Trusted development only. The returned source is an editable copy.
    /// Authority stays in the separate sealed module, never in the cache stats.
    pub fn read_checked(
        &mut self,
        path: impl AsRef<Path>,
        sources: &dyn Sources,
        limits: ModuleLimits,
    ) -> LangResult<(Loaded, std::sync::Arc<ink_core::core::CheckedModule>)> {
        let previous = self.previous.clone();
        let mut admitted = None;
        let loaded = self.assemble(path.as_ref(), sources, limits, &mut |p| {
            admitted = Some(match &previous {
                Some(old) => old.recheck(p.clone())?,
                None => (ink_core::core::CheckedModule::from_source(p.clone())?, 0),
            });
            Ok(())
        })?;
        let (checked, reused) = admitted.ok_or("missing checked module")?;
        let module = std::sync::Arc::new(checked);
        let stats = &mut self.cache.get_mut().stats;
        stats.reused_bodies = reused;
        stats.inferred_bodies = loaded.program.functions.len() - reused;
        self.previous = Some(module.clone());
        Ok((loaded, module))
    }
    fn assemble(
        &mut self,
        path: &Path,
        sources: &dyn Sources,
        limits: ModuleLimits,
        admit: &mut dyn FnMut(&Program) -> LangResult<()>,
    ) -> LangResult<Loaded> {
        self.cache.get_mut().seen.clear();
        self.cache.get_mut().stats = Reuse::default();
        let loaded = load_impl(path, sources, limits, Some(&self.cache), admit);
        let cache = self.cache.get_mut();
        cache.headers.retain(|path, _| cache.seen.contains(path));
        cache.syntax.retain(|path, _| cache.seen.contains(path));
        loaded
    }
}
impl ParseCache {
    fn header(&mut self, path: &Path, text: String, remaining: usize) -> LangResult<Node> {
        self.seen.insert(path.to_owned());
        if let Some(node) = self.headers.get(path) {
            if node.original.as_ref().unwrap_or(&node.text) == &text
                && node.token_count <= remaining
            {
                self.stats.reused_headers += 1;
                return Ok(node.clone());
            }
        }
        self.stats.lexed += 1;
        let node = header(path.to_owned(), text, remaining)?;
        self.headers.insert(path.to_owned(), node.clone());
        Ok(node)
    }
    fn surface(
        &mut self,
        path: &Path,
        expanded: String,
        records: BTreeSet<String>,
    ) -> LangResult<SurfaceProgram> {
        if let Some((old, imports, parsed)) = self.syntax.get(path) {
            if *old == expanded && *imports == records {
                self.stats.reused_syntax += 1;
                return Ok(parsed.clone());
            }
        }
        self.stats.parsed += 1;
        let parsed = parse_surface(&expanded, records.iter().cloned())?;
        self.syntax
            .insert(path.to_owned(), (expanded, records, parsed.clone()));
        Ok(parsed)
    }
}
type Replacements = Vec<(usize, usize, usize, usize)>;
struct Expanded {
    text: String,
    imports: BTreeSet<String>,
    mapping: Replacements,
}
struct Loader<'a> {
    sources: &'a dyn Sources,
    cache: Option<&'a std::cell::RefCell<ParseCache>>,
    limits: ModuleLimits,
    nodes: Vec<Node>,
    finished: Vec<usize>,
    linked: Vec<BTreeMap<String, String>>,
    indices: BTreeMap<PathBuf, usize>,
    active: BTreeSet<PathBuf>,
    modules: BTreeMap<String, PathBuf>,
    occupied: Option<BTreeSet<String>>,
    total: usize,
    token_count: usize,
}
impl Loader<'_> {
    // Maintain depth-first declaration order without using the native stack.
    fn visit(&mut self, entry: &Path) -> LangResult<()> {
        if entry.as_os_str().is_empty() {
            return Err("empty module path".into());
        }
        enum Visit {
            Open(Option<usize>, PathBuf),
            Close(usize),
        }
        let mut pending = vec![Visit::Open(None, entry.to_path_buf())];
        while let Some(frame) = pending.pop() {
            let (parent, import) = match frame {
                Visit::Open(parent, import) => (parent, import),
                Visit::Close(index) => {
                    self.active.remove(&self.nodes[index].path);
                    self.finished.push(index);
                    continue;
                }
            };
            let from = parent.map(|i: usize| self.nodes[i].path.as_path());
            let path = if import.to_str().is_some_and(|s| s.starts_with("std:")) {
                import
            } else {
                self.sources.resolve(from, &import)?
            };
            if self.active.contains(&path) {
                return Err(format!("import cycle through {}", path.display()));
            }
            let index = if let Some(&i) = self.indices.get(&path) {
                i
            } else {
                if self.nodes.len() >= self.limits.files {
                    return Err(format!("module graph exceeds {} files", self.limits.files));
                }
                let available = self
                    .limits
                    .file_bytes
                    .min(self.limits.total_bytes - self.total);
                let text = match path.to_str() {
                    Some(n) if n.starts_with("std:") => standard(n)
                        .ok_or_else(|| format!("unknown standard module {n}"))?
                        .to_owned(),
                    _ => self.sources.read(&path, available)?,
                };
                if text.len() > available {
                    return Err(format!(
                        "{}: module source size limit exceeded ({available} bytes available)",
                        path.display()
                    ));
                }
                self.total += text.len();
                let remaining = self.limits.tokens - self.token_count;
                let mut node = if let Some(cache) = self.cache {
                    cache.borrow_mut().header(&path, text, remaining)
                } else {
                    header(path.clone(), text, remaining)
                }
                .map_err(|e| format!("{}: {e}", path.display()))?;
                if self.sources.sealed() && !path.to_str().is_some_and(|s| s.starts_with("std:")) {
                    if let Some(token) = node.tokens.iter().find(|t| {
                        t.text.starts_with("__ink_")
                            || t.text.strip_prefix("ink_m").is_some_and(|suffix| {
                                suffix.len() == 64 && suffix.bytes().all(|b| b.is_ascii_hexdigit())
                            })
                    }) {
                        return Err(positioned_diagnostic(
                            &node,
                            token.start,
                            "reserved linker identifier",
                        ));
                    }
                }
                self.token_count += node.token_count;
                if !node.graphics.is_empty()
                    && (cfg!(target_arch = "wasm32") || self.sources.sealed())
                {
                    return Err("graphics require a trusted application source graph".into());
                }
                node.module = self.sources.identity(&path, &node.module)?;
                if let Some(prior) = self.modules.insert(node.module.clone(), path.clone()) {
                    return Err(format!(
                        "module {} is declared by both {} and {}",
                        node.module,
                        prior.display(),
                        path.display()
                    ));
                }
                let index = self.nodes.len();
                self.active.insert(path.clone());
                self.indices.insert(path, index);
                pending.push(Visit::Close(index));
                pending.extend(
                    node.imports
                        .iter()
                        .rev()
                        .map(|i| Visit::Open(Some(index), PathBuf::from(&i.path))),
                );
                self.linked.push(names(&node, index == 0));
                self.nodes.push(node);
                index
            };
            if let Some(parent) = parent {
                self.nodes[parent].deps.push(index);
            }
        }
        self.reserve_names();
        Ok(())
    }
    fn reserve_names(&mut self) {
        if self.nodes.iter().any(|n| n.has_abstract_records) {
            self.occupied = Some(
                self.nodes
                    .iter()
                    .flat_map(|n| n.tokens.iter())
                    .filter(|t| identifier(&t.text))
                    .map(|t| t.text.clone())
                    .collect(),
            );
        }
    }
    fn expand(&self, index: usize) -> LangResult<Expanded> {
        let node = &self.nodes[index];
        let mut replacements: Vec<(usize, usize, String)> = node
            .imports
            .iter()
            .map(|i| {
                (
                    i.start,
                    i.end,
                    node.text[i.start..i.end]
                        .chars()
                        .map(|c| if c == '\n' { '\n' } else { ' ' })
                        .collect(),
                )
            })
            .collect();
        let aliases: BTreeSet<String> = node.imports.iter().map(|i| i.alias.clone()).collect();
        let mut imported_records = BTreeSet::new();
        let mut bindings = BTreeMap::new();
        for (import, &dep) in node.imports.iter().zip(&node.deps) {
            bindings.insert(import.alias.as_str(), (import.end, dep));
            for n in &self.nodes[dep].records {
                imported_records.insert(self.linked[dep][n].clone());
            }
        }
        let local = bindings::local_receivers(&node.tokens, &aliases);
        // Scan once per source, not once per import.
        for (position, window) in node.tokens.windows(3).enumerate() {
            if window[1].text != "." || local.contains(&position) {
                continue;
            }
            let Some(&(end, dep)) = bindings.get(window[0].text.as_str()) else {
                continue;
            };
            let after_spread = position >= 3
                && node.tokens[position - 3].text == "{"
                && node.tokens[position - 2].text == "."
                && node.tokens[position - 1].text == ".";
            if (position > 0 && node.tokens[position - 1].text == "." && !after_spread)
                || window[0].start < end
            {
                continue;
            }
            let target = &self.nodes[dep];
            let name = &window[2].text;
            if target.private_states.contains(name) {
                return Err(format!("private state {name} cannot be imported"));
            }
            if !self.sources.allow(&node.path, &target.path, name) {
                return Err(positioned_diagnostic(
                    node,
                    window[2].start,
                    &format!("private declaration {name} cannot be imported"),
                ));
            }
            let value = self.linked[dep].get(name).ok_or_else(|| {
                positioned_diagnostic(
                    node,
                    window[2].start,
                    &format!("{} has no declaration {name}", window[0].text),
                )
            })?;
            replacements.push((window[0].start, window[2].end, value.clone()));
        }
        replacements.sort_by_key(|r| r.0);
        let mut text = String::with_capacity(node.text.len());
        let mut end = 0;
        let mut mapping = Vec::with_capacity(replacements.len());
        for (start, finish, value) in replacements {
            if start < end {
                return Err("overlapping namespace references".into());
            }
            if text.len() + (start - end) + value.len() > MAX_SOURCE_BYTES {
                return Err(format!(
                    "{}: expanded module exceeds parser limit",
                    node.path.display()
                ));
            }
            text.push_str(&node.text[end..start]);
            let begin = text.len();
            text.push_str(&value);
            mapping.push((begin, text.len(), start, finish));
            end = finish;
        }
        text.push_str(&node.text[end..]);
        Ok(Expanded { text, imports: imported_records, mapping })
    }
    fn program(
        &self,
        index: usize,
        observe: Option<&mut ink_core::origins::Origins>,
        hints: Option<&InitializerTypes>,
    ) -> LangResult<SurfaceProgram> {
        let node = &self.nodes[index];
        let Expanded { text, imports: imported_records, mapping } = self.expand(index)?;
        let mut written = None;
        let mut parsed = if let Some(imports) = hints {
            // The ordinary parse cache is keyed by text and record names,
            // neither of which tracks a changed return type in a dependency.
            parse_with_initializers(&text, imported_records, imports, observe.is_some())
                .map(|(surface, ranges)| {
                    written = ranges;
                    surface
                })
        } else if observe.is_some() {
            parse_with_origins(&text, imported_records).map(|(surface, ranges)| {
                written = Some(ranges);
                surface
            })
        } else if let Some(cache) = self.cache {
            cache
                .borrow_mut()
                .surface(&node.path, text, imported_records)
        } else {
            parse_surface(&text, imported_records)
        }
        .map_err(|e| source_diagnostic(node, &mapping, e))?;
        if let Some(occupied) = &self.occupied {
            parsed.mark_accesses_avoiding(occupied)?;
        }
        let raw = written.map(|w| (w, parsed.program.clone()));
        parsed.program = link(parsed.program, &self.linked[index])
            .map_err(|e| format!("{}: {e}", node.path.display()))?;
        if let (Some(origins), Some((written, raw))) = (observe, raw) {
            let scopes = node.declarations.iter().enumerate().map(|(i, d)| {
                let end = node.declarations.get(i + 1).map_or(node.text.len(), |next| next.start);
                (d.name.clone(), d.end..end)
            }).collect();
            origins.register(written, &raw, &parsed.program, index, &scopes, |at| original_byte(&mapping, at))?;
        }
        let mapping = &self.linked[index];
        for hole in &mut parsed.holes {
            for (_, t) in &mut hole.args {
                if let Some(t) = t {
                    ty(t, &mapping);
                }
            }
            if let ink_core::holes::Family::Choice(t) = &mut hole.family {
                ty(t, &mapping);
            }
        }
        for effect in &mut parsed.effects {
            effect.params.iter_mut().for_each(|(_, t)| ty(t, &mapping));
            ty(&mut effect.result, &mapping);
        }
        for task in &mut parsed.tasks {
            task.params.iter_mut().for_each(|(_, t)| ty(t, &mapping));
            ty(&mut task.result, &mapping);
            task.steps
                .iter_mut()
                .filter_map(|s| s.ty.as_mut())
                .for_each(|t| ty(t, &mapping));
        }
        parsed.abstract_records = parsed
            .abstract_records
            .into_iter()
            .map(|(mut name, owner)| {
                renamed(&mut name, &mapping);
                (name, owner)
            })
            .collect();
        parsed.aliases = parsed
            .aliases
            .into_iter()
            .map(|(mut n, mut t)| {
                renamed(&mut n, &mapping);
                ty(&mut t, &mapping);
                (n, t)
            })
            .collect();
        parsed.parameters = parsed
            .parameters
            .into_iter()
            .map(|(mut n, vars)| {
                renamed(&mut n, &mapping);
                (n, vars)
            })
            .collect();
        parsed.constant_parameters = parsed
            .constant_parameters
            .into_iter()
            .map(|(mut n, vars)| {
                renamed(&mut n, &mapping);
                (n, vars)
            })
            .collect();
        for (name, args) in parsed.applications.values_mut() {
            renamed(name, &mapping);
            for t in args {
                ty(t, &mapping);
            }
        }
        for (input, output) in parsed.callback_types.values_mut() {
            ty(input, &mapping);
            ty(output, &mapping);
        }
        parsed.payload_enums = parsed
            .payload_enums
            .into_iter()
            .map(|(mut n, v)| {
                renamed(&mut n, &mapping);
                (n, v)
            })
            .collect();
        for arms in parsed.matches.values_mut() {
            for (root, _, _) in arms {
                renamed(root, &mapping);
            }
        }
        Ok(parsed)
    }
}
fn original_byte(mapping: &[(usize, usize, usize, usize)], n: usize) -> Option<usize> {
    let i = mapping.partition_point(|&(begin, ..)| begin <= n);
    if i == 0 {
        return Some(n);
    }
    let (_, end, original, finish) = mapping[i - 1];
    if n < end { Some(original) } else { finish.checked_add(n - end) }
}
fn source_diagnostic(
    node: &Node,
    mapping: &[(usize, usize, usize, usize)],
    error: String,
) -> String {
    let Some((message, position)) = error.rsplit_once(" at byte ") else {
        return format!("{}: {error}", node.path.display());
    };
    let token = position.split_whitespace().next().unwrap_or("");
    let Some(offset) = token
        .parse::<usize>()
        .ok()
        .and_then(|n| original_byte(mapping, n))
        .filter(|&n| n <= node.text.len())
    else {
        return format!("{}: {error}", node.path.display());
    };
    positioned_diagnostic(node, offset, message)
}
fn positioned_diagnostic(node: &Node, offset: usize, message: &str) -> String {
    let source = node.original.as_deref().unwrap_or(&node.text);
    let offset = (0..=offset.min(source.len()))
        .rev()
        .find(|n| source.is_char_boundary(*n))
        .unwrap_or(0);
    let before = &source[..offset];
    let line = before.bytes().filter(|b| *b == b'\n').count() + 1;
    let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    let excerpt = source[offset..].split('\n').next().unwrap_or("");
    format!(
        "{}:{line}:{column}: {message}\n  {excerpt}",
        node.path.display()
    )
}
#[path = "modules/bindings.rs"]
mod bindings;
#[path = "modules/diagnostic.rs"]
mod diagnostic;
// The semantic checker remains authoritative. On failure, repeat its public
// function inference only to identify a declaration that produced that same
// error. This does not accept, repair or alter the linked program.
fn function_error_origin<'a>(
    loader: &'a Loader,
    program: &Program,
    error: &str,
) -> Option<(&'a Node, usize)> {
    for function in &program.functions {
        let result = check::params_env(&function.params)
            .and_then(|env| check::infer_as(&function.body, &env, program, &function.result));
        if result.err().as_deref() != Some(error) {
            continue;
        }
        for (index, node) in loader.nodes.iter().enumerate() {
            for (original, linked) in &loader.linked[index] {
                if linked != &function.name {
                    continue;
                }
                for pair in node.tokens.windows(2) {
                    if pair[0].text == "fn" && &pair[1].text == original {
                        return Some((node, pair[0].start));
                    }
                }
            }
        }
    }
    None
}
/// Return a checked module together with its source records. Admit it
/// inside the loader's diagnostic context once. Admission
/// runs the full checker, including frozen state and core wire validation.
#[cfg(not(target_arch = "wasm32"))]
pub fn load_checked(path: &Path) -> LangResult<(Loaded, crate::core::CheckedModule)> {
    use crate::core::CheckedModule;
    if path.extension().is_none_or(|ext| ext != "ink") {
        let source = load(path)?;
        let checked = CheckedModule::from_source(source.program.clone())?;
        return Ok((source, checked));
    }
    let mut checked = None;
    let source = load_impl(
        path,
        &FileSources,
        ModuleLimits::default(),
        None,
        &mut |program| {
            checked = Some(CheckedModule::from_source(program.clone())?);
            Ok(())
        },
    )?;
    Ok((source, checked.ok_or("source admission did not run")?))
}
pub fn load(path: impl AsRef<Path>) -> LangResult<Loaded> {
    let path = path.as_ref();
    #[cfg(not(target_arch = "wasm32"))]
    if path.file_name().is_some_and(|s| s == "ink.json")
        || path.extension().is_some_and(|ext| ext == "inkpkg")
    {
        return crate::packages::open(path, None)?
            .compile(ModuleLimits::default())
            .map(|p| p.0);
    }
    load_with_limits(path, ModuleLimits::default())
}
/// Source assembly for exporting unproved termination obligations. This returns
/// raw Program data, never a CheckedModule or executable admission witness.
pub fn load_for_termination(path: impl AsRef<Path>) -> LangResult<Loaded> {
    load_impl(
        path.as_ref(),
        &FileSources,
        ModuleLimits::default(),
        None,
        &mut check::check_termination_source,
    )
}
/// One file a source load reads. Standard modules are named `std:...`.
#[cfg(not(target_arch = "wasm32"))]
pub struct SourceInput {
    pub path: PathBuf,
    pub sha256: String,
}
/// The files `load` reads for one `.ink` source, in visit order, found by the
/// loader's own import walk and header lexer. Nothing is linked or checked,
/// so the list witnesses no type and admits no program.
#[cfg(not(target_arch = "wasm32"))]
pub fn source_inputs(path: impl AsRef<Path>) -> LangResult<Vec<SourceInput>> {
    let mut loader = new_loader(&FileSources, ModuleLimits::default(), None);
    loader.visit(path.as_ref())?;
    Ok(loader
        .nodes
        .iter()
        .map(|node| SourceInput {
            path: node.path.clone(),
            sha256: format!(
                "{:x}",
                Sha256::digest(node.original.as_ref().unwrap_or(&node.text).as_bytes())
            ),
        })
        .collect())
}
pub fn load_with_limits(path: impl AsRef<Path>, limits: ModuleLimits) -> LangResult<Loaded> {
    load_from(path, &FileSources, limits)
}
pub fn load_from(
    path: impl AsRef<Path>,
    sources: &dyn Sources,
    limits: ModuleLimits,
) -> LangResult<Loaded> {
    load_impl(path.as_ref(), sources, limits, None, &mut check::check)
}
fn assemble_surface(loader: &Loader, mut origins: Option<&mut ink_core::origins::Origins>) -> LangResult<SurfaceProgram> {
    // A mutable local needs its type before loop and branch lowering. Only
    // defer modules that cannot infer it in isolation. Dependencies finish
    // before their importers, even in diamonds. Preserve the original source
    // order for assembly (including state, action and diagnostic identities).
    let mut modules = Vec::with_capacity(loader.nodes.len());
    for (i, node) in loader.nodes.iter().enumerate() {
        match loader.program(i, origins.as_deref_mut(), None) {
            Ok(module) => modules.push(Some(module)),
            Err(e) if !node.deps.is_empty() && e.contains("cannot infer type of mutable local ") => {
                modules.push(None);
            }
            Err(e) => return Err(e),
        }
    }
    if modules.iter().any(Option::is_none) {
        let mut hints = InitializerTypes::default();
        for &i in &loader.finished {
            if modules[i].is_none() {
                modules[i] = Some(loader.program(i, origins.as_deref_mut(), Some(&hints))?);
            }
            hints.include(modules[i].as_ref().ok_or("missing linked declarations")?);
        }
    }
    let mut ordered = modules.into_iter().map(|m| m.ok_or("missing source module"));
    let mut surface = ordered.next().ok_or("missing root module")??;
    let program = &mut surface.program;
    if program.module.contains('.') {
        program.module = format!("ink_module_{:x}", Sha256::digest(program.module.as_bytes()));
    }
    for i in 1..loader.nodes.len() {
        let parsed = ordered.next().ok_or("missing imported module")??;
        if !parsed.holes.is_empty()
            || !parsed.hole_guards.is_empty()
            || !parsed.objectives.is_empty()
        {
            return Err(format!(
                "{}: learn holes, hole guards and objectives are supported in the root module only",
                loader.nodes[i].path.display()
            ));
        }
        if !parsed.effects.is_empty() || !parsed.tasks.is_empty() {
            return Err(format!(
                "{}: effects and tasks are supported in the root module only",
                loader.nodes[i].path.display()
            ));
        }
        surface.abstract_records.extend(parsed.abstract_records);
        for (name, origin) in parsed.access_origins {
            if surface
                .access_origins
                .get(&name)
                .is_some_and(|previous| previous != &origin)
            {
                return Err("source origin collision".into());
            }
            surface.access_origins.insert(name, origin);
        }
        surface.aliases.extend(parsed.aliases);
        surface.parameters.extend(parsed.parameters);
        surface.applications.extend(parsed.applications);
        surface.callback_types.extend(parsed.callback_types);
        surface.payload_enums.extend(parsed.payload_enums);
        surface.matches.extend(parsed.matches);
        surface
            .constant_parameters
            .extend(parsed.constant_parameters);
        let p = parsed.program;
        program
            .contracts
            .specifications
            .extend(p.contracts.specifications);
        program
            .contracts
            .implementations
            .extend(p.contracts.implementations);
        program.contracts.invariants.extend(p.contracts.invariants);
        program
            .contracts
            .private_states
            .extend(p.contracts.private_states);
        program
            .contracts
            .learning
            .trainable
            .extend(p.contracts.learning.trainable);
        program
            .contracts
            .learning
            .adaptive
            .extend(p.contracts.learning.adaptive);
        program
            .contracts
            .learning
            .learn
            .extend(p.contracts.learning.learn);
        program
            .contracts
            .value_invariants
            .extend(p.contracts.value_invariants);
        program.termination.measures.extend(p.termination.measures);
        program.functions.extend(p.functions);
        program.actions.extend(p.actions);
        program.rules.extend(p.rules);
        program.ids.extend(p.ids);
        program.states.extend(p.states);
        program.keeps.extend(p.keeps);
        for (n, v) in p.records {
            if program.records.insert(n.clone(), v).is_some() {
                return Err(format!("linked record collision {n}"));
            }
        }
        for (n, v) in p.enums {
            if program.enums.insert(n.clone(), v).is_some() {
                return Err(format!("linked enum collision {n}"));
            }
        }
        for (n, v) in p.events {
            if program.events.insert(n.clone(), v).is_some() {
                return Err(format!("linked event collision {n}"));
            }
        }
    }
    Ok(surface)
}
fn new_loader<'a>(sources: &'a dyn Sources, limits: ModuleLimits, cache: Option<&'a std::cell::RefCell<ParseCache>>) -> Loader<'a> {
    Loader {
        sources,
        cache,
        limits,
        linked: vec![],
        occupied: None,
        token_count: 0,
        nodes: vec![],
        finished: vec![],
        indices: BTreeMap::new(),
        active: BTreeSet::new(),
        modules: BTreeMap::new(),
        total: 0,
    }
}
fn load_impl(
    path: &Path,
    sources: &dyn Sources,
    limits: ModuleLimits,
    cache: Option<&std::cell::RefCell<ParseCache>>,
    admit: &mut dyn FnMut(&Program) -> LangResult<()>,
) -> LangResult<Loaded> {
    let mut loader = new_loader(sources, limits, cache);
    loader.visit(path)?;
    #[cfg(not(target_arch = "wasm32"))]
    let graphics = crate::graphics::compile(loader.nodes.iter().filter_map(|node| {
        let source = node.original.as_ref()?;
        Some(crate::graphics::Unit {
            path: &node.path,
            source,
            regions: &node.graphics,
            aliases: node
                .imports
                .iter()
                .zip(&node.deps)
                .filter_map(|(import, index)| {
                    (!loader.nodes[*index].graphics.is_empty())
                        .then_some((import.alias.as_str(), loader.nodes[*index].module.as_str()))
                })
                .collect(),
            module: &node.module,
        })
    }))?;
    let surface = assemble_surface(&loader, None)?;
    let value_states = surface
        .program
        .states
        .iter()
        .filter_map(|state| {
            let mut ty = &state.ty;
            // Resolve ordinary aliases for source descriptions. Elaboration checks
            // alias recursion and remains authoritative for types and state layout.
            for _ in 0..64 {
                let Type::Named(n) = ty else { break };
                let Some(next) = surface.aliases.get(n) else {
                    break;
                };
                ty = next;
            }
            (!matches!(ty, Type::Table(..))).then(|| state.name.clone())
        })
        .collect();
    let program = if limits == ModuleLimits::DEVELOPMENT {
        surface.elaborate_for_development()
    } else {
        surface.elaborate()
    }.map_err(|e| {
        let site = diagnostic::elaboration(&loader, &e);
        diagnostic::format(&loader, site, e)
    })?;
    admit(&program).map_err(|e| {
        let site = diagnostic::locate(&loader, &program, &e);
        diagnostic::format(&loader, site, e)
    })?;
    let mut type_names = SourceTypeNames::default();
    let mut files = Vec::with_capacity(loader.nodes.len());
    for (mut node, symbols) in loader.nodes.into_iter().zip(loader.linked) {
        for declaration in &mut node.declarations {
            declaration.linked = symbols[&declaration.name].clone();
        }
        for (name, linked) in symbols {
            if has_nominal_type(&program, &linked) {
                type_names.insert(&node.module, name, linked);
            }
        }
        let source = node.original.unwrap_or(node.text);
        files.push(SourceFile {
            declarations: node.declarations,
            #[cfg(not(target_arch = "wasm32"))]
            graphics_blocks: node.graphics,
            #[cfg(not(target_arch = "wasm32"))]
            imports: node
                .imports
                .into_iter()
                .map(|import| import.alias)
                .zip(node.deps)
                .collect(),
            path: node.path,
            module: node.module,
            sha256: format!("{:x}", Sha256::digest(source.as_bytes())),
            source,
        });
    }
    Ok(Loaded {
        #[cfg(not(target_arch = "wasm32"))]
        graphics,
        package_exports: None,
        value_states,
        program,
        files,
        type_names,
    })
}

/// Lexical outline for incomplete editor documents. It carries no permission
/// or admission facts. Published package APIs always use a checked Interface.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn outline(
    path: &Path,
    source: &str,
) -> LangResult<(String, Vec<Declaration>, BTreeMap<String, String>)> {
    let mut node = header(path.to_owned(), source.to_owned(), MAX_SOURCE_TOKENS)?;
    // Keep graphics symbols discoverable without putting them in the CPU
    // linker's namespace. Only index module-scope declarations.
    for region in &node.graphics {
        let words = tokens(&source[region.clone()], MAX_SOURCE_TOKENS)?;
        let mut depth = 0usize;
        for pair in words.windows(2) {
            let keyword = &pair[0].text;
            match keyword.as_str() {
                "{" => depth += 1,
                "}" => depth = depth.saturating_sub(1),
                "fn" | "record" | "struct" | "const" | "alias" | "uniform" | "storage"
                | "texture" | "sampler"
                    if depth == 1 && identifier(&pair[1].text) =>
                {
                    let name = &pair[1];
                    node.declarations.push(Declaration {
                        kind: keyword.clone(),
                        name: name.text.clone(),
                        linked: name.text.clone(),
                        start: region.start + name.start,
                        end: region.start + name.end,
                    });
                }
                _ => {}
            }
        }
    }
    node.declarations.sort_by_key(|d| d.start);
    Ok((
        node.module,
        node.declarations,
        node.imports
            .into_iter()
            .map(|i| (i.alias, i.path))
            .collect(),
    ))
}
