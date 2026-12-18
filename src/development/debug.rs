//! Read-only time travel over one private, checked reference invocation.
//! The recording cursor never replays host effects or mutates a live runtime.
use super::*;
use crate::{
    origins::{SourceMap, Span},
    stateful::trace::{self, Trace},
};
use std::collections::BTreeSet;

const DEFAULT_LIMIT: usize = 8192;

#[derive(serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Mode {
    In,
    Over,
    Out,
    Back,
    Seek,
    Continue,
    ReverseContinue,
}

#[derive(Clone, Copy, Default)]
struct Position {
    line: usize,
    column: usize,
    utf16: usize,
}
impl Position {
    fn lsp(self) -> Value {
        json!({"line":self.line,"character":self.utf16})
    }
}

// Consume a file once even for thousands of distinct stops on a single line.
fn positions(text: &str, offsets: BTreeSet<usize>) -> LangResult<BTreeMap<usize, Position>> {
    let mut result = BTreeMap::new();
    let mut from = 0;
    let mut cursor = Position::default();
    for offset in offsets {
        for c in text
            .get(from..offset)
            .ok_or("invalid reference source range")?
            .chars()
        {
            if c == '\n' {
                cursor.line += 1;
                cursor.column = 0;
                cursor.utf16 = 0;
            } else {
                cursor.column += 1;
                cursor.utf16 += c.len_utf16();
            }
        }
        result.insert(offset, cursor);
        from = offset;
    }
    Ok(result)
}

#[derive(serde::Serialize)]
struct Stop {
    site: usize,
    visit: usize,
    parent: Option<usize>,
    end: usize,
    outcome: &'static str,
    value: Option<Value>,
    value_omitted: bool,
}
pub(super) struct Cursor {
    meta: Value,
    sites: Vec<Value>,
    events: Vec<Stop>,
    index: usize,
}
impl Cursor {
    fn new(
        loaded: &modules::Loaded,
        map: &SourceMap,
        mut meta: Value,
        trace: Trace,
    ) -> LangResult<Self> {
        let mut ids = BTreeMap::new();
        let mut names = BTreeMap::new();
        let mut offsets = BTreeMap::<usize, BTreeSet<usize>>::new();
        for (i, file) in loaded.files.iter().enumerate() {
            for d in &file.declarations {
                names.insert(&*d.linked, (i, d));
            }
        }
        let mut pending = vec![];
        let mut events = vec![];
        for e in trace.events {
            let key = (e.site.declaration.clone(), e.site.ordinal);
            let id = *ids.entry(key).or_insert_with(|| {
                let name = map.template(&e.site.declaration);
                let decl = names.get(name);
                let span = map.get(&e.site.declaration, e.site.ordinal).or_else(|| {
                    decl.map(|(file, d)| Span {
                        file: *file,
                        start: d.start,
                        end: d.end,
                        generated: true,
                    })
                });
                if let Some(s) = span {
                    offsets.entry(s.file).or_default().extend([s.start, s.end]);
                }
                let label = decl.map_or(name, |(_, d)| d.name.as_str());
                pending.push((label.to_owned(), e.site, span));
                pending.len() - 1
            });
            events.push(Stop {
                site: id,
                parent: e.parent,
                end: e.end,
                visit: e.visit,
                outcome: e.outcome,
                value_omitted: e.value.is_none(),
                value: e.value,
            });
        }
        let mut coordinates = BTreeMap::new();
        for (file, offsets) in offsets {
            let source = loaded.files.get(file).ok_or("missing debug file")?;
            coordinates.insert(file, positions(&source.source, offsets)?);
        }
        let mut sites = vec![];
        for (name, site, span) in pending {
            let mut out = json!({"declaration":name,"ordinal":site.ordinal,"operation":site.operation,"generated":true});
            if let Some(s) = span {
                let file = &loaded.files[s.file];
                let start = coordinates[&s.file][&s.start];
                let end = coordinates[&s.file][&s.end];
                let text = file
                    .source
                    .get(s.start..s.end)
                    .ok_or("invalid debug excerpt")?;
                let excerpt = text.chars().take(160).collect::<String>();
                out["generated"] = json!(s.generated);
                out["file"] = json!(s.file);
                out["line"] = json!(start.line + 1);
                out["column"] = json!(start.column + 1);
                out["bytes"] = json!([s.start, s.end]);
                out["range"] = json!({"start":start.lsp(),"end":end.lsp()});
                out["excerpt_truncated"] = json!(excerpt.len() < text.len());
                out["excerpt"] = json!(excerpt);
            }
            sites.push(out);
        }
        meta["files"] = json!(loaded
            .files
            .iter()
            .map(|f| json!({"path":f.path,"module":f.module,"sha256":f.sha256}))
            .collect::<Vec<_>>());
        meta["count"] = json!(events.len());
        meta["truncated"] = json!(trace.truncated);
        meta["omitted_values"] = json!(trace.omitted_values);
        Ok(Self {
            sites,
            events,
            meta,
            index: 0,
        })
    }

    fn current(&self) -> Value {
        let Some(e) = self.events.get(self.index) else {
            return json!({"index":self.index,"at_end":true});
        };
        let mut parents = vec![];
        let mut cursor = e.parent;
        while let Some(i) = cursor {
            parents.push(i);
            cursor = self.events[i].parent;
        }
        parents.reverse();
        json!({"index":self.index,"at_end":false,"event":e,"site":self.sites[e.site],"stack":parents})
    }
    pub(super) fn step(
        &mut self,
        mode: Mode,
        index: Option<usize>,
        file: Option<usize>,
        line: Option<usize>,
        column: Option<usize>,
    ) -> LangResult<Value> {
        let count = self.events.len();
        let current = self.events.get(self.index);
        let location = file.is_some() || line.is_some() || column.is_some();
        if (index.is_some() && !matches!(mode, Mode::Seek))
            || (location && !matches!(mode, Mode::Continue | Mode::ReverseContinue))
        {
            return Err("unexpected arguments for step mode".into());
        }
        let next = match mode {
            Mode::In => (self.index + 1).min(count),
            Mode::Back => self.index.saturating_sub(1),
            Mode::Over => current.map_or(count, |e| e.end),
            Mode::Out => current
                .and_then(|e| e.parent)
                .map_or(count, |p| self.events[p].end),
            Mode::Seek => index
                .filter(|i| *i <= count)
                .ok_or("seek index outside recording")?,
            Mode::Continue | Mode::ReverseContinue => {
                let file = file.unwrap_or(0);
                if self.meta["files"].get(file).is_none() {
                    return Err("breakpoint file outside recording".into());
                }
                let line = line
                    .filter(|l| *l != 0)
                    .ok_or("breakpoint requires a positive line")?;
                if column == Some(0) {
                    return Err("breakpoint column starts at one".into());
                }
                let matches = |&i: &usize| {
                    let site = &self.sites[self.events[i].site];
                    site["file"] == file
                        && site["line"] == line
                        && column.is_none_or(|c| site["column"] == c)
                        && site["generated"] == false
                };
                if matches!(mode, Mode::Continue) {
                    (self.index + 1..count).find(matches)
                } else {
                    (0..self.index).rev().find(matches)
                }
                .ok_or("no matching breakpoint in this direction")?
            }
        };
        self.index = next;
        Ok(self.current())
    }
}

impl Live {
    /// Produce a bounded preview. Even a successful transaction belongs to
    /// the private copy only. A real call requires an explicit call request.
    pub fn debug(
        &mut self,
        entry: &str,
        arguments: &Value,
        limit: Option<usize>,
    ) -> LangResult<Value> {
        let revision = self
            .revision
            .as_mut()
            .ok_or("no successfully checked revision")?;
        let limit = limit.unwrap_or(DEFAULT_LIMIT);
        if !(1..=trace::MAX_EVENTS).contains(&limit) {
            return Err(format!("trace limit must be in 1..={}", trace::MAX_EVENTS));
        }
        let args = revision.prepare(entry, arguments)?;
        if revision.origins.is_none() {
            revision.origins = Some(revision.loaded.source_map()?);
        }
        let (reply, trace) = if let Some(args) = args {
            let (result, trace) =
                trace::call(&revision.module, entry, args, &mut 10_000_000, limit)?;
            (result.map(|v| json!({"value":v.json()})), trace)
        } else {
            let current = revision.runtime.as_ref().ok_or("no live runtime")?;
            let mut copy = Runtime::restore_checked(&revision.module, &current.checkpoint()?)?;
            let (result, trace) = copy.observe_json(entry, arguments, limit)?;
            (result.map(|v| v.json()), trace)
        };
        let mut meta = json!({"format":"ink-reference-trace-v1","entry":entry,"preview":true,
            "history":self.tape.len(),"identity":revision.module.identity()?});
        match reply {
            Ok(v) => meta["reply"] = v,
            Err(e) => meta["error"] = json!(e),
        }
        let cursor = Cursor::new(
            &revision.loaded,
            revision
                .origins
                .as_ref()
                .ok_or("missing reference source table")?,
            meta,
            trace,
        )?;
        let mut report = cursor.meta.clone();
        report["current"] = cursor.current();
        self.preview = Some(cursor);
        Ok(report)
    }
    pub(super) fn cursor(&mut self) -> LangResult<&mut Cursor> {
        self.preview
            .as_mut()
            .ok_or("no active debug preview".into())
    }
    pub fn trace(&self) -> LangResult<Value> {
        let cursor = self.preview.as_ref().ok_or("no active debug preview")?;
        let mut out = cursor.meta.clone();
        out["sites"] = json!(cursor.sites);
        out["events"] = json!(cursor.events);
        Ok(out)
    }
}

pub(in crate::development) fn command(args: &[String]) -> LangResult<Value> {
    let usage = "expected debug SOURCE ENTRY JSON_ARGUMENT_ARRAY [--limit EXPRESSIONS]";
    let (source, entry, arguments, limit) = match args {
        [source, entry, args] => (source, entry, args, None),
        [source, entry, args, flag, n] if flag == "--limit" => {
            (source, entry, args, Some(n.parse().map_err(|_| usage)?))
        }
        _ => return Err(usage.into()),
    };
    let args = serde_json::from_str(arguments).map_err(|e| e.to_string())?;
    let mut live = Live::default();
    live.reload(Path::new(source), &FileSources, true)?;
    live.debug(entry, &args, limit)?;
    live.trace()
}
