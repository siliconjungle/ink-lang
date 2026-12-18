//! Shader entry provenance uses the checked graphics graph, not the CPU
//! function namespace. Never infer an entry by its position in emitted code.
use super::*;

pub(crate) struct ShaderMaps<'a>(Maps<'a>);

impl<'a> ShaderMaps<'a> {
    pub fn new(files: &'a [SourceFile], identity: String) -> LangResult<Self> {
        let mut origins = BTreeMap::new();
        for (file, source) in files.iter().enumerate() {
            let (mut line, mut column, mut at) = (0, 0, 0);
            for block in &source.graphics_blocks {
                let words = modules::tokens(&source.source[block.clone()], 8_000_000)?;
                for pair in words.windows(2).filter(|w| w[0].text == "fn") {
                    let token = &pair[1];
                    let start = block.start + token.start;
                    let (dy, dx) = coords(&source.source[at..start], start - at);
                    line += dy;
                    column = if dy == 0 { column + dx } else { dx };
                    at = start;
                    let origin = Origin {
                        file,
                        line,
                        column,
                        kind: "shader".into(),
                        name: format!("{}.{}", source.module, token.text),
                    };
                    if origins.insert(token.text.clone(), origin).is_some() {
                        return Err(format!("ambiguous graphics function {}", token.text));
                    }
                }
            }
        }
        Ok(Self(Maps {
            files,
            origins,
            identity,
            calls: Default::default(),
            functions: vec![],
            actions: vec![],
        }))
    }

    fn text(&self, path: &Path, kind: &str, names: BTreeMap<&str, &str>) -> LangResult<()> {
        let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
        let mut found = BTreeMap::new();
        // WGSL may include calls to helpers as well as their definitions.
        // HLSL and MSL mappings use only Naga's translated entry names.
        let words = modules::tokens(&text, 8_000_000)?;
        for triple in words.windows(3) {
            let [before, token, after] = triple else {
                unreachable!()
            };
            if after.text != "(" || kind == "wgsl" && before.text != "fn" {
                continue;
            }
            if let Some(&label) = names.get(token.text.as_str()) {
                if found.insert(token.start, label).is_some() {
                    return Err("ambiguous shader location".into());
                }
            }
        }
        if found.len() != names.len()
            || found.values().copied().collect::<BTreeSet<_>>().len() != names.len()
        {
            return Err(format!("missing or ambiguous {kind} entry point"));
        }
        let (mut line, mut column, mut at) = (0, 0, 0);
        let mut sites = Sites::new();
        for (start, name) in found {
            if !self.0.origins.contains_key(name) {
                return Err(format!("unknown shader entry {name}"));
            }
            let (dy, dx) = coords(&text[at..start], start - at);
            line += dy;
            column = if dy == 0 { column + dx } else { dx };
            at = start;
            sites.insert((line, column), Site::declaration(name));
        }
        self.0.publish(path, kind, text.as_bytes(), sites)
    }

    pub fn wgsl(&self, path: &Path) -> LangResult<()> {
        let names = self
            .0
            .origins
            .keys()
            .map(|n| (n.as_str(), n.as_str()))
            .collect();
        self.text(path, "wgsl", names)
    }

    pub fn translated(
        &self,
        path: &Path,
        kind: &str,
        original: &[naga::EntryPoint],
        labels: &[String],
    ) -> LangResult<()> {
        let names = labels
            .iter()
            .zip(original)
            .map(|(label, entry)| (label.as_str(), entry.name.as_str()))
            .collect::<BTreeMap<_, _>>();
        if original.len() != labels.len() || names.len() != labels.len() {
            return Err("shader entry reflection mismatch".into());
        }
        self.text(path, kind, names)
    }

    /// Each WebGL stage is a separate program with a function named main.
    /// Map the exact decoded string used by the host, not the JSON escapes.
    pub fn glsl(&self, dir: &Path, bundle: &Value) -> LangResult<()> {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let stages = bundle["stages"]
            .as_object()
            .ok_or("missing generated GLSL entries")?;
        for (i, (name, stage)) in stages.iter().enumerate() {
            let code = stage["source"]
                .as_str()
                .ok_or("missing generated GLSL source")?;
            let path = dir.join(format!("stage-{i}.glsl"));
            fs::write(&path, code).map_err(|e| e.to_string())?;
            self.text(&path, "glsl", BTreeMap::from([("main", name.as_str())]))?;
        }
        Ok(())
    }

    pub fn spirv(&self, path: &Path, entries: &[naga::EntryPoint]) -> LangResult<()> {
        let bytes = fs::read(path).map_err(|e| e.to_string())?;
        let sites = binary_sites(&bytes)?;
        let expected = entries
            .iter()
            .map(|e| e.name.as_str())
            .collect::<BTreeSet<_>>();
        let names = sites
            .values()
            .map(|s| s.linked.as_str())
            .collect::<BTreeSet<_>>();
        if names != expected
            || sites.len() != entries.len()
            || names.iter().any(|s| !self.0.origins.contains_key(*s))
        {
            return Err("SPIR-V entry point reflection mismatch".into());
        }
        self.0.publish(path, "spirv", &bytes, sites)
    }
}

// Inspect only the compiler's generated little-endian module. Resolve
// OpEntryPoint to OpFunction by result ID, never by order or debug names.
fn binary_sites(bytes: &[u8]) -> LangResult<Sites> {
    const OP_ENTRY_POINT: u32 = 15;
    const OP_FUNCTION: u32 = 54;
    let word = |start: usize| u32::from_le_bytes(bytes[start..start + 4].try_into().unwrap());
    if bytes.len() < 20 || bytes.len() % 4 != 0 || word(0) != 0x07230203 {
        return Err("invalid SPIR-V header".into());
    }
    let mut at = 20;
    let mut entries = BTreeMap::new();
    let mut sites = Sites::new();
    while at < bytes.len() {
        let first = word(at);
        let width = (first >> 16) as usize * 4;
        if width == 0 || width > bytes.len() - at {
            return Err("invalid SPIR-V instruction length".into());
        }
        match first & 0xffff {
            OP_ENTRY_POINT if width >= 16 => {
                let name = &bytes[at + 12..at + width];
                let end = name
                    .iter()
                    .position(|&b| b == 0)
                    .ok_or("invalid SPIR-V entry name")?;
                let label = std::str::from_utf8(&name[..end]).map_err(|e| e.to_string())?;
                if entries.insert(word(at + 8), label).is_some() {
                    return Err("duplicate SPIR-V entry ID".into());
                }
            }
            OP_FUNCTION if width == 20 => {
                if let Some(name) = entries.remove(&word(at + 8)) {
                    sites.insert((0, at), Site::declaration(name));
                }
            }
            OP_ENTRY_POINT | OP_FUNCTION => return Err("invalid SPIR-V entry instruction".into()),
            _ => {}
        }
        at += width;
    }
    if !entries.is_empty() {
        return Err("missing SPIR-V entry function".into());
    }
    Ok(sites)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_shader_functions_by_id_and_rejects_incomplete_offsets() {
        let bytes = |words: &[u32]| {
            words
                .iter()
                .flat_map(|n| n.to_le_bytes())
                .collect::<Vec<_>>()
        };
        let header = [0x07230203, 0x10000, 0, 90, 0];
        let mut words = header.to_vec();
        words.extend([4 << 16 | 15, 0, 12, b'a' as u32]);
        words.extend([4 << 16 | 15, 0, 19, b'b' as u32]);
        words.extend([5 << 16 | 54, 7, 19, 0, 11]);
        words.extend([5 << 16 | 54, 7, 12, 0, 11]);
        let module = bytes(&words);
        let sites = binary_sites(&module).unwrap();
        assert_eq!(sites[&(0, 52)].linked, "b");
        assert_eq!(sites[&(0, 72)].linked, "a");
        for end in [0, 1, 18, 19, 21, 24, 32, 36, 72, 90] {
            assert!(binary_sites(&module[..end]).is_err(), "{end}");
        }
        for instruction in [0, 15, 54, 1 << 16 | 15, 2 << 16 | 54, 0xffff0000] {
            let mut bad = header.to_vec();
            bad.push(instruction);
            assert!(binary_sites(&bytes(&bad)).is_err());
        }
    }
}
