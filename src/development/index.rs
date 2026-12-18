use super::*;
use std::collections::BTreeMap;
use std::sync::OnceLock;
const EXAMPLES: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/examples.rs"));
const WRITING: &str = include_str!("../../docs/writing-ink.md");
const STANDARD_GUIDE: &str = include_str!("../../docs/standard-library.md");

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
// The guide describes already indexed symbols. It cannot introduce or
// rename exports, add source offsets or participate in compilation.
fn standard_notes() -> BTreeMap<(&'static str, &'static str), &'static str> {
    let mut notes = BTreeMap::new();
    let mut module = "";
    for line in STANDARD_GUIDE.lines() {
        if let Some(id) = line.strip_prefix("## ") {
            module = id;
        } else if let Some((name, note)) = line.strip_prefix("- `").and_then(|s| s.split_once("` "))
        {
            notes.insert((module, name), note);
        }
    }
    notes
}

#[test]
fn guide_covers_every_indexed_symbol_exactly_once() {
    let mut notes: BTreeMap<_, _> = standard_notes()
        .into_iter()
        .map(|((module, name), note)| ((module, name.to_owned()), note))
        .collect();
    let count = STANDARD_GUIDE
        .lines()
        .filter(|line| line.starts_with("- `"))
        .count();
    assert_eq!(
        count,
        notes.len(),
        "duplicate or malformed standard library note"
    );
    for &(id, source) in modules::STANDARD {
        let (entries, _) = symbols(Path::new(id), source).unwrap();
        assert!(!entries.is_empty(), "{id}");
        for entry in entries {
            let name = entry.name;
            let note = notes
                .remove(&(id, name.clone()))
                .unwrap_or_else(|| panic!("missing {id}.{name}"));
            assert!(!note.trim().is_empty(), "empty note for {id}.{name}");
        }
    }
    assert!(notes.is_empty(), "stale notes: {:?}", notes.keys());
}

pub(super) fn standard() -> &'static BTreeMap<String, Vec<Symbol>> {
    static CATALOG: OnceLock<BTreeMap<String, Vec<Symbol>>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let notes = standard_notes();
        modules::STANDARD
            .iter()
            .map(|(id, source)| {
                let mut items = symbols(Path::new(id), source)
                    .map(|(s, _)| s)
                    .unwrap_or_default();
                for item in &mut items {
                    if let Some(note) = notes.get(&(*id, item.name.as_str())) {
                        if !item.documentation.is_empty() {
                            item.documentation.insert_str(0, "\n\n");
                        }
                        item.documentation.insert_str(0, note);
                    }
                }
                (id.to_string(), items)
            })
            .collect()
    })
}
fn matches(text: &str, query: &str) -> bool {
    query.is_empty() || text.to_lowercase().contains(query)
}
pub(super) fn guide(query: &str) -> LangResult<String> {
    let query = query.to_lowercase();
    let mut matches = WRITING
        .split("\n## ")
        .enumerate()
        .filter(|(_, text)| matches(text, &query));
    let Some((first, text)) = matches.next() else {
        return Err("No matching section. Try ink guide, ink reference or ink examples.".into());
    };
    let mut guide = if first == 0 {
        String::new()
    } else {
        "## ".to_owned()
    };
    guide.push_str(text);
    for (_, section) in matches {
        guide.push_str("\n## ");
        guide.push_str(section);
    }
    Ok(guide)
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
    let reserved = ink_core::check::reserved_function_names()
        .filter(|name| matches(name, &query))
        .collect::<std::collections::BTreeSet<_>>();
    // Keep legacy proof-format searches available after the source guide.
    let sections = [WRITING, include_str!("../../docs/source-syntax.md")]
        .iter()
        .flat_map(|text| text.split("\n## "))
        .filter(|section| matches(section, &query))
        .collect::<Vec<_>>();
    json!({"format":1,"keywords":keywords,"builtins":builtins,"standard":symbols,
        "reserved_functions":reserved,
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
