//! Version 3 source maps at declaration boundaries. Emitted locations come
//! from the generated file, Wasm name/code sections or per-entry shader plan.
//! Never claim a source location for a helper with no surviving declaration.
use super::*;
use crate::{core::CheckedModule, modules::SourceFile};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

struct Origin {
    file: usize,
    name: String,
    kind: String,
    line: usize,
    column: usize,
}

pub struct Maps<'a> {
    files: &'a [SourceFile],
    origins: BTreeMap<String, Origin>,
    functions: Vec<String>,
    actions: Vec<String>,
    identity: String,
}
fn coords(text: &str, at: usize) -> (usize, usize) {
    let left = &text[..at];
    (
        left.bytes().filter(|b| *b == b'\n').count(),
        left.rsplit('\n')
            .next()
            .unwrap_or("")
            .encode_utf16()
            .count(),
    )
}
fn vlq(n: i64, output: &mut String) {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut value = (n.unsigned_abs() << 1) | u64::from(n < 0);
    loop {
        let digit = value & 31;
        value >>= 5;
        output.push(ALPHABET[(digit + if value != 0 { 32 } else { 0 }) as usize] as char);
        if value == 0 {
            break;
        }
    }
}

type Sites = BTreeMap<(usize, usize), String>;
impl<'a> Maps<'a> {
    pub fn new(files: &'a [SourceFile], module: &CheckedModule) -> LangResult<Self> {
        let mut origins = BTreeMap::new();
        for (file, source) in files.iter().enumerate() {
            // Advance through source once even for a large generated module.
            let (mut line, mut column, mut at) = (0, 0, 0);
            for d in &source.declarations {
                let (dy, dx) = coords(&source.source[at..d.start], d.start - at);
                line += dy;
                column = if dy == 0 { column + dx } else { dx };
                at = d.start;
                if !matches!(d.kind.as_str(), "fn" | "change" | "query" | "keep") {
                    continue;
                }
                origins.insert(
                    d.linked.clone(),
                    Origin {
                        file,
                        name: format!("{}.{}", source.module, d.name),
                        kind: d.kind.clone(),
                        line,
                        column,
                    },
                );
            }
        }
        let p = module.program();
        Ok(Self {
            files,
            origins,
            functions: p.functions.iter().map(|f| f.name.clone()).collect(),
            actions: p.actions.iter().map(|f| f.name.clone()).collect(),
            identity: module.identity()?,
        })
    }

    fn publish(&self, path: &Path, kind: &str, bytes: &[u8], sites: Sites) -> LangResult<()> {
        let mut names = vec![];
        let mut sources = vec![];
        let mut content = vec![];
        let mut rows = vec![];
        let mut file_indexes = BTreeMap::new();
        let mut name_indexes = BTreeMap::new();
        let (mut y, mut x, mut file, mut line, mut col, mut name) = (0, 0, 0, 0, 0, 0);
        let mut mappings = String::new();
        for ((gy, gx), linked) in sites {
            let Some(origin) = self.origins.get(&linked) else {
                continue;
            };
            let f = *file_indexes.entry(origin.file).or_insert_with(|| {
                let source = &self.files[origin.file];
                let root = self.files[0].path.parent().unwrap_or_else(|| Path::new(""));
                let path = source.path.strip_prefix(root).unwrap_or(&source.path);
                sources.push(path.to_string_lossy().replace('\\', "/"));
                content.push(source.source.as_str());
                sources.len() - 1
            });
            let n = *name_indexes.entry(origin.name.clone()).or_insert_with(|| {
                names.push(origin.name.as_str());
                names.len() - 1
            });
            if gy != y {
                for _ in y..gy {
                    mappings.push(';');
                }
                y = gy;
                x = 0;
            } else if !rows.is_empty() {
                mappings.push(',');
            }
            for (a, b) in [
                (gx, x),
                (f, file),
                (origin.line, line),
                (origin.column, col),
                (n, name),
            ] {
                vlq(a as i64 - b as i64, &mut mappings);
            }
            (x, file, line, col, name) = (gx, f, origin.line, origin.column, n);
            rows.push(json!({"generated":[gy,gx],"source":f,"original":[line,col],"name":n,"kind":origin.kind,"linked":linked}));
        }
        let map = json!({"version":3,"file":path.file_name().unwrap_or_default().to_string_lossy(),
            "sources":sources,"sourcesContent":content,"names":names,"mappings":mappings,
            "x_ink":{"format":1,"target":kind,"granularity":"declaration","core_sha256":self.identity,
                "artifact_sha256":format!("{:x}",Sha256::digest(bytes)),"entries":rows}});
        let mut file = path.as_os_str().to_owned();
        file.push(".map");
        fs::write(file, serde_json::to_vec(&map).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())
    }
    pub fn javascript(&self, path: &Path) -> LangResult<()> {
        let code = fs::read_to_string(path).map_err(|e| e.to_string())?;
        let mut sites = Sites::new();
        for (i, line) in code.lines().enumerate() {
            let trimmed = line.trim_start();
            for (prefix, items) in [
                ("function __fn", &self.functions),
                ("function __action", &self.actions),
                ("function __into", &self.functions),
                ("function __prepareFn", &self.functions),
            ] {
                let Some((number, _)) =
                    trimmed.strip_prefix(prefix).and_then(|s| s.split_once('('))
                else {
                    continue;
                };
                if let Some(item) = number.parse::<usize>().ok().and_then(|n| items.get(n)) {
                    sites.insert((i, line.len() - trimmed.len()), item.clone());
                }
            }
        }
        self.publish(path, "javascript", code.as_bytes(), sites)
    }
    pub fn rust(&self, dir: &Path) -> LangResult<()> {
        let path = dir.join("src/lib.rs");
        let code = fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let mut sites = Sites::new();
        for (i, line) in code.lines().enumerate() {
            let trimmed = line.trim_start();
            let Some(symbol) = trimmed
                .strip_prefix("pub fn ")
                .or_else(|| trimmed.strip_prefix("fn "))
                .and_then(|s| s.split_once('(').map(|(name, _)| name))
            else {
                continue;
            };
            if let Some(name) = rust_name(symbol) {
                sites.insert((i, line.len() - trimmed.len()), name.to_owned());
            }
        }
        self.publish(&path, "rust", code.as_bytes(), sites)
    }
    /// Preserve functions when building a debug map. No host exports are added.
    pub fn keep_symbols(source: &str) -> String {
        let mut output = String::with_capacity(source.len());
        for line in source.split_inclusive('\n') {
            let start = line.trim_start();
            if ["pub fn function_l_", "fn action_l_", "fn keep_l_"]
                .iter()
                .any(|prefix| start.starts_with(prefix))
            {
                output.push_str("#[inline(never)]\n");
            }
            output.push_str(line);
        }
        output
    }
    pub fn wasm(&self, path: &Path) -> LangResult<()> {
        use wasmparser::{KnownCustom, Name, Parser, Payload, TypeRef};
        let bytes = fs::read(path).map_err(|e| e.to_string())?;
        let mut functions = vec![];
        let mut imports = 0;
        let mut names = BTreeMap::new();
        for section in Parser::new(0).parse_all(&bytes) {
            match section.map_err(|e| e.to_string())? {
                Payload::ImportSection(section) => {
                    for entry in section {
                        if matches!(entry.map_err(|e| e.to_string())?.ty, TypeRef::Func(_)) {
                            imports += 1;
                        }
                    }
                }
                Payload::CodeSectionEntry(body) => functions.push(
                    body.get_operators_reader()
                        .map_err(|e| e.to_string())?
                        .original_position(),
                ),
                Payload::CustomSection(section) => {
                    if let KnownCustom::Name(reader) = section.as_known() {
                        for group in reader {
                            if let Name::Function(list) = group.map_err(|e| e.to_string())? {
                                for entry in list {
                                    let entry = entry.map_err(|e| e.to_string())?;
                                    let decoded =
                                        format!("{:#}", rustc_demangle::demangle(entry.name));
                                    if let Some(name) = decoded.split("::").find_map(rust_name) {
                                        names.insert(entry.index as usize, name.to_owned());
                                    }
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        let mut sites = Sites::new();
        for (i, offset) in functions.into_iter().enumerate() {
            if let Some(name) = names.get(&(i + imports)) {
                sites.insert((0, offset), name.clone());
            }
        }
        if !self.origins.is_empty() && sites.is_empty() {
            return Err(
                "no surviving Ink function symbols in Wasm, keep symbol names for source mapping"
                    .into(),
            );
        }
        self.publish(path, "wasm32", &bytes, sites)
    }
    pub fn gpu(&self, dir: &Path) -> LangResult<()> {
        let metadata = fs::read(dir.join("manifest.json")).map_err(|e| e.to_string())?;
        let manifest: Value = serde_json::from_slice(&metadata).map_err(|e| e.to_string())?;
        if dir.join("program.mjs").is_file() {
            self.javascript(&dir.join("program.mjs"))?;
        }
        if dir.join("cpu/src/lib.rs").is_file() {
            self.rust(&dir.join("cpu"))?;
        }
        let mut mapped = BTreeSet::new();
        if let Some(functions) = manifest["functions"].as_array() {
            for function in functions {
                let Some(name) = function["name"].as_str() else {
                    continue;
                };
                if let Some(child) = function["bundle"].as_str() {
                    let bundle = checked_path(dir, child)?;
                    let nested: Value = serde_json::from_slice(
                        &fs::read(bundle.join("manifest.json")).map_err(|e| e.to_string())?,
                    )
                    .map_err(|e| e.to_string())?;
                    self.shaders(&bundle, name, &nested["functions"], &mut mapped)?;
                } else {
                    self.shaders(dir, name, function, &mut mapped)?;
                }
            }
        }
        Ok(())
    }
    fn shaders(
        &self,
        dir: &Path,
        name: &str,
        info: &Value,
        mapped: &mut BTreeSet<PathBuf>,
    ) -> LangResult<()> {
        let mut pending = vec![info];
        while let Some(value) = pending.pop() {
            match value {
                Value::Object(fields) => pending.extend(fields.values()),
                Value::Array(values) => pending.extend(values),
                Value::String(shader) if shader.ends_with(".wgsl") => {
                    let path = checked_path(dir, shader)?;
                    if !mapped.insert(path.clone()) {
                        continue;
                    }
                    let text = fs::read_to_string(&path).map_err(|e| e.to_string())?;
                    let mut sites = Sites::new();
                    for (i, line) in text.lines().enumerate() {
                        if let Some(column) = line.find("@compute") {
                            sites.insert((i, column), name.to_owned());
                        }
                    }
                    self.publish(&path, "wgsl", text.as_bytes(), sites)?;
                }
                _ => {}
            }
        }
        Ok(())
    }
}

fn checked_path(dir: &Path, relative: &str) -> LangResult<PathBuf> {
    let path = Path::new(relative);
    if relative.is_empty()
        || !path
            .components()
            .all(|p| matches!(p, std::path::Component::Normal(_)))
    {
        return Err("non-relative generated bundle member".into());
    }
    Ok(dir.join(path))
}
fn rust_name(symbol: &str) -> Option<&str> {
    ["function_l_", "action_l_", "keep_l_"]
        .iter()
        .find_map(|p| symbol.strip_prefix(p))
}

#[cfg(test)]
mod tests {
    #[test]
    fn source_map_vlq_vectors() {
        for (n, want) in [
            (0, "A"),
            (1, "C"),
            (-1, "D"),
            (16, "gB"),
            (-16, "hB"),
            (123, "2H"),
        ] {
            let mut s = String::new();
            super::vlq(n, &mut s);
            assert_eq!(s, want);
        }
    }
}
