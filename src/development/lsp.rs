//! A synchronous LSP 3.17 subset. The server never runs editor buffers.
//! UTF-16 positions are converted only at protocol boundaries.
use super::{
    index::{self, Symbol},
    live::Overlays,
    *,
};
use crate::modules::{Incremental, ModuleLimits, Sources};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    io::{BufRead, Write},
    sync::OnceLock,
};

fn decode(uri: &str) -> LangResult<PathBuf> {
    let path = uri
        .strip_prefix("file://")
        .ok_or("expected an absolute file URI")?;
    if !path.starts_with('/') {
        return Err("nonlocal file URI".into());
    }
    let mut result = vec![];
    let mut bytes = path.as_bytes().iter().copied();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let mut digit = || {
                bytes
                    .next()
                    .and_then(|d| (d as char).to_digit(16))
                    .ok_or("invalid escaped URI")
            };
            result.push((digit()? * 16 + digit()?) as u8);
        } else {
            result.push(b);
        }
    }
    let path = String::from_utf8(result).map_err(|_| "non-UTF8 URI")?;
    #[cfg(windows)]
    let path = path.strip_prefix('/').unwrap_or(&path);
    super::live::canonical(Path::new(&path))
}
fn uri(path: &Path) -> String {
    let raw = path.to_string_lossy();
    #[cfg(windows)]
    let raw = format!("/{}", raw.replace('\\', "/"));
    let mut uri = "file://".to_owned();
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || b"/._-~:".contains(&b) {
            uri.push(b as char);
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri
}
#[cfg(test)]
fn position(text: &str, pos: usize) -> Value {
    let prefix = &text[..pos];
    json!({"line":prefix.bytes().filter(|b|*b==b'\n').count(),"character":prefix.rsplit('\n').next().unwrap_or("").encode_utf16().count()})
}
fn offset(text: &str, pos: &Value) -> LangResult<usize> {
    let line = pos["line"].as_u64().ok_or("missing position line")? as usize;
    let character = pos["character"]
        .as_u64()
        .ok_or("missing position character")? as usize;
    let start = if line == 0 {
        0
    } else {
        text.match_indices('\n')
            .nth(line - 1)
            .map(|(i, _)| i + 1)
            .ok_or("position after end")?
    };
    let tail = text[start..]
        .split('\n')
        .next()
        .unwrap_or("")
        .trim_end_matches('\r');
    let mut current = 0;
    for (i, c) in tail.char_indices() {
        if character == current {
            return Ok(start + i);
        }
        current += c.len_utf16();
        if character < current {
            return Err("position splits a UTF-16 pair".into());
        }
    }
    Ok(start + tail.len())
}
fn edit(mut text: String, changes: &[Value]) -> LangResult<String> {
    for change in changes {
        let new = change["text"].as_str().ok_or("change requires text")?;
        if let Some(range) = change.get("range") {
            let start = offset(&text, &range["start"])?;
            let end = offset(&text, &range["end"])?;
            if end < start {
                return Err("reversed edit range".into());
            }
            text.replace_range(start..end, new);
        } else {
            text = new.into();
        }
        if text.len() > ModuleLimits::DEVELOPMENT.file_bytes {
            return Err("editor file exceeds limit".into());
        }
    }
    Ok(text)
}
fn identifier(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}
fn at(text: &str, cursor: usize) -> (Option<&str>, &str) {
    let left = &text[..cursor];
    let start = left.trim_end_matches(identifier).len();
    let end = text.len() - text[cursor..].trim_start_matches(identifier).len();
    let qualifier = text[..start]
        .trim_end()
        .strip_suffix('.')
        .map(str::trim_end)
        .map(|prefix| &prefix[prefix.trim_end_matches(identifier).len()..]);
    (qualifier, &text[start..end])
}
mod bindings;
mod calls;
fn symbol_kind(kind: &str) -> u32 {
    match kind {
        "record" => 23,
        "enum" => 10,
        "type" | "id" => 5,
        "state" | "keep" => 13,
        "event" => 24,
        _ => 12,
    }
}
fn completion_kind(kind: &str) -> u32 {
    match kind {
        "record" => 22,
        "enum" => 13,
        "state" | "keep" | "local" | "parameter" => 6,
        "field" => 5,
        "event" => 23,
        "type" | "id" => 7,
        _ => 3,
    }
}
fn range(s: &Symbol) -> Value {
    let line = s.line - 1;
    let start = s.utf16_column;
    json!({"start":{"line":line,"character":start},
        "end":{"line":line,"character":start+s.name.encode_utf16().count()}})
}
fn read(reader: &mut impl BufRead) -> LangResult<Option<Value>> {
    let mut size = None;
    let mut bytes = 0usize;
    loop {
        let mut header = String::new();
        let n = std::io::Read::take(&mut *reader, 8193)
            .read_line(&mut header)
            .map_err(|e| e.to_string())?;
        if n == 0 && bytes == 0 {
            return Ok(None);
        }
        bytes += n;
        if n == 0 || bytes > 8192 {
            return Err("invalid LSP header".into());
        }
        if header == "\r\n" || header == "\n" {
            break;
        }
        let (name, value) = header.split_once(':').ok_or("invalid LSP header")?;
        if name.eq_ignore_ascii_case("Content-Length") {
            if size.is_some() {
                return Err("duplicate LSP length".into());
            }
            size = Some(
                value
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| "invalid LSP length")?,
            );
        }
    }
    let size = size.ok_or("missing LSP length")?;
    if size > 32 << 20 {
        return Err("LSP request exceeds 32 MiB".into());
    }
    let mut buffer = vec![0; size];
    reader.read_exact(&mut buffer).map_err(|e| e.to_string())?;
    serde_json::from_slice(&buffer)
        .map(Some)
        .map_err(|e| e.to_string())
}
fn send(out: &mut impl Write, value: &Value) -> LangResult<()> {
    let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    write!(out, "Content-Length: {}\r\n\r\n", bytes.len())
        .and_then(|_| out.write_all(&bytes))
        .and_then(|_| out.flush())
        .map_err(|e| e.to_string())
}

#[derive(Default)]
struct Server {
    sources: Overlays,
    versions: BTreeMap<PathBuf, i64>,
    published: BTreeSet<PathBuf>,
    cache: BTreeMap<PathBuf, Incremental>,
    // Each entry belongs to exactly one open overlay version. On-disk
    // imports still pass through the workspace path checks on every read.
    outlines: BTreeMap<PathBuf, OnceLock<index::Outline>>,
    shutdown: bool,
}
impl Server {
    fn initialize(&mut self, params: &Value) -> Value {
        self.sources.roots = params["workspaceFolders"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| decode(f["uri"].as_str()?).ok())
            .collect();
        if self.sources.roots.is_empty() {
            if let Some(root) = params["rootUri"].as_str().and_then(|u| decode(u).ok()) {
                self.sources.roots.push(root);
            }
        }
        json!({"serverInfo":{"name":"Ink","version":env!("CARGO_PKG_VERSION")},"capabilities":{
            "positionEncoding":"utf-16","textDocumentSync":{"openClose":true,"change":2,"save":true},
            "completionProvider":{"triggerCharacters":[".","\""]},"definitionProvider":true,"hoverProvider":true,
            "signatureHelpProvider":{"triggerCharacters":["(",","]},
            "documentSymbolProvider":true,"workspaceSymbolProvider":true}})
    }
    fn document(params: &Value) -> LangResult<PathBuf> {
        decode(
            params["textDocument"]["uri"]
                .as_str()
                .ok_or("missing document URI")?,
        )
    }
    fn update(&mut self, method: &str, params: &Value) -> LangResult<()> {
        let path = Self::document(params)?;
        if path.extension().is_none_or(|e| e != "ink") {
            return Err("expected .ink document".into());
        }
        let doc = &params["textDocument"];
        let version = doc["version"].as_i64().unwrap_or(0);
        match method {
            "textDocument/didOpen" => {
                if !self.sources.roots.iter().any(|p| path.starts_with(p)) {
                    self.sources
                        .roots
                        .push(path.parent().ok_or("expected a file")?.to_owned());
                }
                let source = doc["text"].as_str().ok_or("missing document text")?;
                if source.len() > ModuleLimits::DEVELOPMENT.file_bytes {
                    return Err("editor file exceeds limit".into());
                }
                self.sources.documents.insert(path.clone(), source.into());
                self.outlines.insert(path.clone(), OnceLock::new());
                self.versions.insert(path, version);
            }
            "textDocument/didChange" => {
                if self.versions.get(&path).is_some_and(|v| version <= *v) {
                    return Ok(());
                }
                let text = self
                    .sources
                    .documents
                    .get(&path)
                    .ok_or("document not open")?;
                let text = edit(
                    text.clone(),
                    params["contentChanges"]
                        .as_array()
                        .ok_or("missing changes")?,
                )?;
                self.sources.documents.insert(path.clone(), text);
                self.outlines.insert(path.clone(), OnceLock::new());
                self.versions.insert(path, version);
            }
            "textDocument/didClose" => {
                self.sources.documents.remove(&path);
                self.versions.remove(&path);
                self.outlines.remove(&path);
                self.cache.remove(&path);
            }
            _ => {}
        }
        Ok(())
    }
    fn publish(&mut self, out: &mut impl Write) -> LangResult<()> {
        let mut reports: BTreeMap<PathBuf, Vec<Value>> = BTreeMap::new();
        for file in self.sources.documents.keys() {
            reports.entry(file.clone()).or_default();
            let checked = self.cache.entry(file.clone()).or_default().read_checked(
                file,
                &self.sources,
                ModuleLimits::DEVELOPMENT,
            );
            if let Err(error) = checked {
                let d = diagnostic(&error, Some(file));
                let path = d["path"]
                    .as_str()
                    .map(PathBuf::from)
                    .filter(|p| {
                        p.is_absolute()
                            && self.sources.roots.iter().any(|root| p.starts_with(root))
                            && p.extension().is_some_and(|e| e == "ink")
                    })
                    .unwrap_or_else(|| file.clone());
                let source = self
                    .sources
                    .read(&path, ModuleLimits::DEVELOPMENT.file_bytes)
                    .ok();
                let point = |line: u64, column: u64| {
                    let line = line.saturating_sub(1);
                    let column = column.saturating_sub(1);
                    let character = source
                        .as_ref()
                        .and_then(|text| {
                            text.lines().nth(line as usize).map(|s| {
                                s.chars()
                                    .take(column as usize)
                                    .map(char::len_utf16)
                                    .sum::<usize>()
                            })
                        })
                        .unwrap_or(0);
                    json!({"line":line,"character":character})
                };
                let start = point(
                    d["line"].as_u64().unwrap_or(1),
                    d["column"].as_u64().unwrap_or(1),
                );
                let end = match (d["end_line"].as_u64(), d["end_column"].as_u64()) {
                    (Some(line), Some(column)) => point(line, column),
                    _ => start.clone(),
                };
                let report = json!({"severity":1,"source":"ink","code":d["code"],"message":d["message"],"range":{"start":start,"end":end}});
                let entry = reports.entry(path).or_default();
                if !entry.contains(&report) {
                    entry.push(report);
                }
            }
        }
        let current = reports.keys().cloned().collect();
        for path in self.published.difference(&current) {
            reports.entry(path.clone()).or_default();
        }
        self.published = current;
        for (file, diagnostics) in reports {
            let mut params = json!({"uri":uri(&file),"diagnostics":diagnostics});
            if let Some(v) = self.versions.get(&file) {
                params["version"] = json!(v);
            }
            send(
                out,
                &json!({"jsonrpc":"2.0","method":"textDocument/publishDiagnostics","params":params}),
            )?;
        }
        Ok(())
    }
    fn outline(&self, path: &Path, text: &str) -> &index::Outline {
        self.outlines[path].get_or_init(|| index::symbols(path, text).unwrap_or_default())
    }
    fn workspace(&self, query: &str) -> Value {
        let mut results = vec![];
        let query = query.to_lowercase();
        for (file, text) in &self.sources.documents {
            for s in &self.outline(file, text).0 {
                if s.name.to_lowercase().contains(&query) {
                    results.push(
                        json!({"name":s.name,"kind":symbol_kind(&s.kind),"containerName":s.module,
                        "location":{"uri":uri(file),"range":range(s)}}),
                    );
                }
            }
        }
        json!(results)
    }
    fn feature(&self, method: &str, params: &Value) -> LangResult<Value> {
        if method == "workspace/symbol" {
            return Ok(self.workspace(params["query"].as_str().unwrap_or("")));
        }
        let file = Self::document(params)?;
        let text = self
            .sources
            .documents
            .get(&file)
            .ok_or("document not open")?;
        let (declarations, aliases) = self.outline(&file, text);
        let mut items = Cow::Borrowed(declarations.as_slice());
        if method == "textDocument/documentSymbol" {
            return Ok(json!(items.iter().map(|s|{
                let r=range(s);
                json!({"name":s.name,"detail":s.signature,"kind":symbol_kind(&s.kind),"range":r,"selectionRange":r})
            }).collect::<Vec<_>>()));
        }
        let cursor = offset(text, &params["position"])?;
        let call = if method == "textDocument/signatureHelp" {
            let Some(call) = calls::active(text, cursor) else {
                return Ok(Value::Null);
            };
            Some(call)
        } else {
            None
        };
        let (qualifier, sought) = at(text, call.map_or(cursor, |c| c.0));
        // Inspect the original document before local bindings and imported
        // members replace this scope. Keep hover and signature help available
        // for an already-typed method so it can explain the restriction.
        let pure = items
            .iter()
            .rev()
            .find(|s| s.end <= cursor)
            .is_some_and(|s| s.kind == "fn");
        let locals = bindings::locals(&items, text, cursor);
        if !locals.is_empty() {
            let shadowed = locals
                .iter()
                .map(|s| s.name.as_str())
                .collect::<BTreeSet<_>>();
            let items = items.to_mut();
            items.retain(|s| !shadowed.contains(s.name.as_str()));
            items.extend(locals);
        }
        let mut location = None;
        let member = qualifier.filter(|alias| !aliases.contains_key(*alias));
        let explicit = member
            .and_then(|name| bindings::type_name(&items, name))
            .map(str::to_owned);
        let (namespace, record) = if let Some(ty) = explicit.as_deref() {
            match ty.split_once('.') {
                Some((alias, record)) => (Some(alias), Some(record)),
                None => (None, Some(ty)),
            }
        } else {
            (qualifier, None)
        };
        if let Some(alias) = namespace {
            items = Cow::Borrowed(&[]);
            if let Some(path) = aliases.get(alias) {
                if let Some(standard) = index::standard().get(path) {
                    items = Cow::Borrowed(standard.as_slice());
                } else if let Ok(path) = self.sources.resolve(Some(&file), Path::new(path)) {
                    let external = self
                        .sources
                        .read(&path, ModuleLimits::DEVELOPMENT.file_bytes)?;
                    items = Cow::Owned(index::symbols(&path, &external)?.0);
                    // A private state from another module cannot be imported.
                    items.to_mut().retain(|s| {
                        s.kind != "state"
                            || !external[..s.start].trim_end().ends_with("private state")
                    });
                    location = Some((path, external));
                }
            }
        }
        if let Some(record) = record {
            let contents = if let Some((_, remote)) = &location {
                Some(remote.as_str())
            } else if let Some(id) = namespace.and_then(|a| aliases.get(a)) {
                modules::standard(id)
            } else if namespace.is_none() {
                Some(text.as_str())
            } else {
                None
            };
            items = Cow::Owned(
                contents
                    .map(|s| bindings::fields(&items, record, s))
                    .unwrap_or_default(),
            );
        }
        let matching = || calls::lookup(member, explicit.as_deref(), sought);
        if let Some((_, argument)) = call {
            if let Some(found) = items.iter().find(|s| s.name == sought) {
                return Ok(calls::source(found, argument));
            }
            return Ok(if qualifier.is_some() && member.is_none() {
                Value::Null
            } else {
                calls::builtin(matching(), argument)
            });
        }
        if method == "textDocument/completion" {
            let before = text[..cursor]
                .rsplit('\n')
                .next()
                .unwrap_or("")
                .trim_start();
            if before.starts_with("import ") && before.matches('"').count() == 1 {
                return Ok(json!(index::standard()
                    .keys()
                    .map(|name| json!({"label":name,"kind":9}))
                    .collect::<Vec<_>>()));
            }
            let mut result: Vec<_> = items
                .iter()
                .map(|s| {
                    json!({"label":s.name,"kind":completion_kind(&s.kind),"detail":s.signature,
                       "documentation":s.documentation})
                })
                .collect();
            if qualifier.is_none() {
                result.extend(
                    index::KEYWORDS
                        .iter()
                        .map(|name| json!({"label":name,"kind":14})),
                );
                result.extend(
                    signatures::entries()
                        .iter()
                        .map(|item| calls::completion(item)),
                );
                result.extend(aliases.keys().map(|name| json!({"label":name,"kind":9})));
            } else if let Some(receiver) = member {
                result.extend(
                    calls::lookup(Some(receiver), explicit.as_deref(), "")
                        .filter(|entry| !pure || !entry.action_only)
                        .map(calls::completion),
                );
            }
            return Ok(json!({"isIncomplete":false,"items":result}));
        }
        let Some(found) = items.iter().find(|s| s.name == sought) else {
            if method == "textDocument/hover"
                && !sought.is_empty()
                && (qualifier.is_none() || member.is_some())
            {
                let body = matching()
                    .map(|item| item.hover())
                    .collect::<Vec<_>>()
                    .join("\n\n");
                if !body.is_empty() {
                    return Ok(json!({"contents":{"kind":"plaintext","value":body}}));
                }
            }
            return Ok(Value::Null);
        };
        if method == "textDocument/hover" {
            return Ok(
                json!({"contents":{"kind":"plaintext","value":format!("{}\n{}\n{}",found.module,found.signature,found.documentation)}}),
            );
        }
        if let Some((path, _)) = location {
            return Ok(json!({"uri":uri(&path),"range":range(found)}));
        }
        if qualifier.is_none() || found.path == file {
            return Ok(json!({"uri":uri(&file),"range":range(found)}));
        }
        // Standard library source is embedded. Only return a file location
        // when the open checkout contains the identical library.
        if let Some(id) = found.path.to_str() {
            if let Some(builtin) = modules::standard(id) {
                let stem = id.trim_start_matches("std:");
                for root in &self.sources.roots {
                    for dir in ["stdlib", "knowledge/libraries"] {
                        if let Ok(path) = self.sources.resolve(
                            Some(&root.join("main.ink")),
                            &Path::new(dir).join(format!("{stem}.ink")),
                        ) {
                            if self
                                .sources
                                .read(&path, ModuleLimits::DEVELOPMENT.file_bytes)
                                .as_deref()
                                == Ok(builtin)
                            {
                                return Ok(json!({"uri":uri(&path),"range":range(found)}));
                            }
                        }
                    }
                }
            }
        }
        Ok(Value::Null)
    }
}

pub(super) fn serve(mut input: impl BufRead, mut out: impl Write) -> LangResult<()> {
    let mut server = Server::default();
    while let Some(message) = read(&mut input)? {
        let method = message["method"].as_str().unwrap_or("");
        let params = &message["params"];
        if method == "exit" {
            return if server.shutdown {
                Ok(())
            } else {
                Err("exit before shutdown".into())
            };
        }
        let mut code = -32602;
        let reply = if server.shutdown {
            code = -32600;
            Err("server has shut down".into())
        } else {
            match method {
                "initialize" => Ok(server.initialize(params)),
                "shutdown" => {
                    server.shutdown = true;
                    Ok(Value::Null)
                }
                "textDocument/didOpen"
                | "textDocument/didChange"
                | "textDocument/didClose"
                | "textDocument/didSave" => {
                    if let Err(error) = server.update(method, params) {
                        send(
                            &mut out,
                            &json!({"jsonrpc":"2.0","method":"window/logMessage","params":{"type":1,"message":error}}),
                        )?;
                    } else {
                        server.publish(&mut out)?;
                    }
                    continue;
                }
                "textDocument/hover"
                | "textDocument/signatureHelp"
                | "textDocument/completion"
                | "textDocument/definition"
                | "textDocument/documentSymbol"
                | "workspace/symbol" => server.feature(method, params),
                _ => {
                    code = -32601;
                    Err("method not found".to_string())
                }
            }
        };
        if let Some(id) = message.get("id") {
            let response = match reply {
                Ok(value) => json!({"jsonrpc":"2.0","id":id,"result":value}),
                Err(message) => {
                    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
                }
            };
            send(&mut out, &response)?;
        }
    }
    Ok(())
}
#[cfg(test)]
mod checks {
    use super::*;
    #[test]
    fn positions_round_trip_only_at_codepoint_boundaries() {
        let text = "🐈 and Δ\r\nnext line\n";
        for (i, c) in text.char_indices() {
            if c != '\n' {
                assert_eq!(offset(text, &position(text, i)).unwrap(), i);
            }
        }
        assert!(offset(text, &json!({"line":0,"character":1})).is_err());
        let after=edit(text.into(),&[json!({"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":2}},"text":"猫"})]).unwrap();
        assert_eq!(after, "猫 and Δ\r\nnext line\n");
    }
}
