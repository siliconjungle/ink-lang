use super::*;
const MAGIC: &[u8; 8] = b"INKPORT1";
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub type_id: String,
    pub schema: u32,
    pub links: BTreeSet<String>,
    pub data: Vec<u8>,
}
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Document {
    pub revision: u64,
    pub entries: BTreeMap<String, Record>,
}

fn put_bytes(out: &mut Vec<u8>, data: &[u8]) -> LangResult<()> {
    if data.len() > MAX_VALUE || out.len() + 4 + data.len() + 32 > MAX_DOCUMENT {
        return Err("portable byte limit".into());
    }
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    Ok(())
}
struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> LangResult<&'a [u8]> {
        let (head, rest) = self
            .0
            .split_at_checked(n)
            .ok_or("truncated portable record")?;
        self.0 = rest;
        Ok(head)
    }
    fn number(&mut self) -> LangResult<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn bytes(&mut self, max: usize) -> LangResult<&'a [u8]> {
        let n = self.number()? as usize;
        if n > max {
            return Err("portable field size limit".into());
        }
        self.take(n)
    }
    fn key(&mut self) -> LangResult<String> {
        let s = std::str::from_utf8(self.bytes(512)?).map_err(|_| "expected UTF-8")?;
        if !valid_key(s) {
            return Err("invalid object or type key".into());
        }
        Ok(s.to_owned())
    }
}
impl Document {
    pub fn encode(&self) -> LangResult<Vec<u8>> {
        if self.entries.len() > MAX_ITEMS {
            return Err("too many portable records".into());
        }
        let mut bytes = MAGIC.to_vec();
        bytes.extend_from_slice(&self.revision.to_le_bytes());
        bytes.extend_from_slice(&(self.entries.len() as u32).to_le_bytes());
        for (key, item) in &self.entries {
            if !valid_key(key)
                || !valid_key(&item.type_id)
                || item.schema == 0
                || item.links.len() > MAX_LINKS
            {
                return Err("invalid portable record metadata".into());
            }
            put_bytes(&mut bytes, key.as_bytes())?;
            put_bytes(&mut bytes, item.type_id.as_bytes())?;
            bytes.extend_from_slice(&item.schema.to_le_bytes());
            bytes.extend_from_slice(&(item.links.len() as u32).to_le_bytes());
            for link in &item.links {
                if !self.entries.contains_key(link) || !valid_key(link) {
                    return Err(format!("unresolved portable link {link}"));
                }
                put_bytes(&mut bytes, link.as_bytes())?;
            }
            put_bytes(&mut bytes, &item.data)?;
        }
        bytes.extend_from_slice(&Sha256::digest(&bytes));
        Ok(bytes)
    }
    pub fn decode(bytes: &[u8]) -> LangResult<Self> {
        Self::decode_limited(bytes, MAX_ITEMS, MAX_ITEMS * MAX_LINKS)
    }
    pub(crate) fn decode_limited(
        bytes: &[u8],
        max_records: usize,
        mut remaining_links: usize,
    ) -> LangResult<Self> {
        if bytes.len() < 52 || bytes.len() > MAX_DOCUMENT {
            return Err("invalid portable document size".into());
        }
        let (body, checksum) = bytes.split_at(bytes.len() - 32);
        if &Sha256::digest(body)[..] != checksum {
            return Err("invalid portable checksum".into());
        }
        let mut r = Reader(body);
        if r.take(8)? != MAGIC {
            return Err("unsupported portable format".into());
        }
        let revision = u64::from_le_bytes(r.take(8)?.try_into().unwrap());
        let count = r.number()? as usize;
        if count > MAX_ITEMS.min(max_records) {
            return Err("too many portable records".into());
        }
        let mut entries = BTreeMap::new();
        for _ in 0..count {
            let key = r.key()?;
            if entries
                .last_key_value()
                .is_some_and(|(prev, _)| prev >= &key)
            {
                return Err("noncanonical or duplicate portable record".into());
            }
            let type_id = r.key()?;
            let schema = r.number()?;
            let n = r.number()? as usize;
            if schema == 0 || n > MAX_LINKS {
                return Err("invalid schema or link count".into());
            }
            remaining_links = remaining_links
                .checked_sub(n)
                .ok_or("portable link budget exhausted")?;
            let mut links = BTreeSet::new();
            for _ in 0..n {
                let target = r.key()?;
                if links.last().is_some_and(|prev| prev >= &target) {
                    return Err("noncanonical or duplicate portable link".into());
                }
                links.insert(target);
            }
            let data = r.bytes(MAX_VALUE)?.to_vec();
            entries.insert(
                key,
                Record {
                    type_id,
                    schema,
                    links,
                    data,
                },
            );
        }
        if !r.0.is_empty() {
            return Err("trailing portable document bytes".into());
        }
        if entries
            .values()
            .flat_map(|r| r.links.iter())
            .any(|key| !entries.contains_key(key))
        {
            return Err("unresolved portable link".into());
        }
        Ok(Self { revision, entries })
    }
    /// Export only selected roots and their transitive, explicitly linked data.
    /// Cycles retain their identity. No source, code or capability is activated.
    pub fn select<'a>(&self, keys: impl IntoIterator<Item = &'a str>) -> LangResult<Self> {
        let mut output = Self::default();
        let mut queue = BTreeSet::new();
        for key in keys {
            if !valid_key(key) || queue.len() >= MAX_ITEMS {
                return Err("invalid portable selection".into());
            }
            queue.insert(key.to_owned());
        }
        while let Some(key) = queue.pop_first() {
            if output.entries.contains_key(&key) {
                continue;
            }
            let item = self
                .entries
                .get(&key)
                .ok_or_else(|| format!("missing record {key}"))?;
            queue.extend(item.links.iter().cloned());
            output.entries.insert(key, item.clone());
        }
        output.encode()?;
        Ok(output)
    }
    /// Stable IDs cannot overwrite an existing object during an import.
    pub fn combine(&self, other: &Document) -> LangResult<Self> {
        other.encode()?;
        let mut next = self.clone();
        for (key, record) in &other.entries {
            if next.entries.insert(key.clone(), record.clone()).is_some() {
                return Err(format!("portable ID collision {key}"));
            }
        }
        next.encode()?;
        Ok(next)
    }
}
