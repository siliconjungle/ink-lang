use super::*;
use std::collections::BTreeMap;
use std::sync::OnceLock;
const EXAMPLES: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/examples.rs"));

pub(super) const KEYWORDS: &[&str] = &[
    "module",
    "graphics",
    "import",
    "as",
    "record",
    "type",
    "id",
    "enum",
    "fn",
    "state",
    "keep",
    "query",
    "change",
    "event",
    "reads",
    "writes",
    "emits",
    "emit",
    "let",
    "var",
    "for",
    "in",
    "if",
    "else",
    "return",
    "abort",
    "pub",
    "private",
    "requires",
    "ensures",
    "invariant",
    "decreases",
    "rule",
    "implementation",
    "effect",
    "task",
    "learn",
];
#[derive(Debug, Clone, serde::Serialize)]
pub struct Symbol {
    pub name: String,
    pub kind: String,
    pub signature: String,
    pub documentation: String,
    pub path: PathBuf,
    pub module: String,
    pub line: usize,
    pub column: usize,
    /// Zero-based UTF-16 offset within the line for editor clients.
    pub utf16_column: usize,
    pub start: usize,
    pub end: usize,
}
pub(super) type Outline = (Vec<Symbol>, BTreeMap<String, String>);

pub(super) fn symbols(path: &Path, source: &str) -> LangResult<Outline> {
    let (module, decls, imports) = modules::outline(path, source)?;
    let mut result = vec![];
    // The outline is ordered by byte offset. Advance the source coordinates
    // once, even if all declarations share a line.
    let (mut line, mut column, mut utf16_column, mut seen) = (1, 1, 0, 0);
    let mut line_offset = 0;
    for d in decls {
        for (offset, ch) in source[seen..d.start].char_indices() {
            if ch == '\n' {
                line_offset = seen + offset + 1;
                line += 1;
                column = 1;
                utf16_column = 0;
            } else {
                column += 1;
                utf16_column += ch.len_utf16();
            }
        }
        seen = d.start;
        let before = &source[..d.start];
        let keyword = before
            .trim_end()
            .strip_suffix(&d.kind)
            .map(str::len)
            .unwrap_or(d.start);
        let mut doc = Vec::new();
        let line_start = if line_offset <= keyword {
            line_offset
        } else {
            source[..keyword].rfind('\n').map(|x| x + 1).unwrap_or(0)
        };
        if source[line_start..keyword].trim_start().is_empty() {
            for line in source[..line_start].lines().rev() {
                let Some(text) = line.trim_start().strip_prefix("//") else {
                    break;
                };
                doc.push(text.trim_start_matches('/').trim());
            }
            doc.reverse();
        }
        let body = &source[d.end..];
        let end = if matches!(d.kind.as_str(), "enum" | "record") {
            body.find('}').map(|n| n + 1)
        } else {
            body.find(['{', ';'])
        }
        .unwrap_or_else(|| body.find('\n').unwrap_or(body.len()));
        let signature = source[keyword..d.end + end]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        result.push(Symbol {
            name: d.name,
            kind: d.kind,
            signature,
            documentation: doc.join("\n"),
            module: module.clone(),
            path: path.to_owned(),
            line,
            column,
            utf16_column,
            start: d.start,
            end: d.end,
        });
    }
    Ok((result, imports))
}
pub(super) fn standard() -> &'static BTreeMap<String, Vec<Symbol>> {
    static CATALOG: OnceLock<BTreeMap<String, Vec<Symbol>>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        modules::STANDARD
            .iter()
            .map(|(id, source)| {
                let items = symbols(Path::new(id), source)
                    .map(|(s, _)| s)
                    .unwrap_or_default();
                (id.to_string(), items)
            })
            .collect()
    })
}
fn matches(text: &str, query: &str) -> bool {
    query.is_empty() || text.to_lowercase().contains(query)
}
pub fn reference(query: &str) -> Value {
    let query = query.to_lowercase();
    let symbols = standard()
        .iter()
        .flat_map(|(name, items)| {
            items.iter().filter(|s| {
                matches(name, &query)
                    || matches(&s.signature, &query)
                    || matches(&s.documentation, &query)
            })
        })
        .collect::<Vec<_>>();
    let builtins: Vec<_> = signatures::entries()
        .iter()
        .filter(|s| s.matches(&query))
        .collect();
    let methods: Vec<_> = signatures::methods()
        .iter()
        .filter(|s| s.matches(&query))
        .collect();
    let keywords: Vec<_> = KEYWORDS.iter().filter(|k| matches(k, &query)).collect();
    let syntax = include_str!("../../docs/source-syntax.md");
    let sections = syntax
        .split("\n## ")
        .filter(|section| matches(section, &query))
        .collect::<Vec<_>>();
    json!({"format":1,"keywords":keywords,"builtins":builtins,"standard":symbols,
        "syntax":sections,"types":signatures::TYPES,"methods":methods,"limits":{"development":modules::ModuleLimits::DEVELOPMENT,
        "restricted":modules::ModuleLimits::RESTRICTED}})
}
pub fn examples(query: &str) -> Value {
    let query = query.to_lowercase();
    json!({"format":1,"examples":EXAMPLES.iter().filter(|(name,s)|matches(name,&query)||matches(s,&query))
        .map(|(name,s)|json!({"path":format!("examples/{name}"),"source":s})).collect::<Vec<_>>()})
}
pub fn package(path: &Path, query: &str) -> LangResult<Value> {
    let query = query.to_lowercase();
    let interfaces = if path.extension().is_some_and(|e| e == "inki") {
        // Treat an interface as documentation only. It grants no imports.
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        let api: crate::packages::Interface =
            serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        api.validate_metadata()?;
        BTreeMap::from([(api.name.clone(), api)])
    } else {
        crate::packages::open(path, None)?
            .compile(modules::ModuleLimits::DEVELOPMENT)?
            .1
    };
    let mut symbols = vec![];
    for (_, api) in interfaces {
        for (name, export) in &api.exports {
            if matches(name, &query) || matches(&export.id, &query) || matches(&export.kind, &query)
            {
                symbols.push(
                    json!({"name":name,"package":api.name,"version":api.version,"export":export}),
                );
            }
        }
    }
    Ok(json!({"format":1,"exports":symbols}))
}
