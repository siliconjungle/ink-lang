//! Bound complete envelopes separately from independently checked JSON fields.
//! No private serde JSON tokens or changes to ordinary JSON value meanings.
use serde::{
    de::{DeserializeOwned, DeserializeSeed, Error, MapAccess, SeqAccess, Visitor},
    Deserialize, Deserializer,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;

// A Record node contributes the variant, its tuple, the fields array,
// and one field pair. The remaining space covers the checked module header.
pub(crate) const SOURCE_DEPTH: usize = crate::core::MAX_EXPRESSION_DEPTH * 4 + 16;
const ENVELOPE_DEPTH: usize = 256;
const FIELD_DEPTH: usize = 128;

// Only the selected program in a function or action replacement can exceed
// the ordinary envelope. A knowledge payload named "selected" has no effect.
// Track the path before deserializing, including when JSON keys are escaped.
#[derive(Clone, Copy)]
enum Path {
    Root,
    Steps,
    Step,
    Package,
    Replacement,
    Selected,
    Program(usize),
    Frozen(usize),
    Other,
}
impl Path {
    fn child(self, key: &[u8], opener: u8, depth: usize) -> Self {
        if let Self::Program(base) = self {
            if depth != base + 2 { return self; }
        }
        if let Self::Frozen(_) = self { return self; }
        if matches!(self, Self::Other) { return self; }
        // Even a fully escaped "action_replacement" fits in this bound.
        if key.len() > 6 * 18 + 2 { return Self::Other; }
        let unescaped;
        let name = if key.contains(&b'\\') {
            let Ok(text) = serde_json::from_slice::<String>(key) else { return Self::Other };
            unescaped = text;
            unescaped.as_bytes()
        } else if key.len() >= 2 {
            &key[1..key.len()-1]
        } else {
            &[]
        };
        match (self, name, opener) {
            (Self::Root, b"steps", b'[') => Self::Steps,
            (Self::Steps, _, b'{') => Self::Step,
            (Self::Step, b"package", b'{') => Self::Package,
            (Self::Root | Self::Package, b"action_replacement", b'{') => Self::Replacement,
            (Self::Package | Self::Replacement, b"selected", b'{') => Self::Selected,
            (Self::Selected, b"program", b'{') => Self::Program(depth - 1),
            // Frozen rows carry JSON data, even in an executable module.
            (Self::Program(base), b"frozen", _) => Self::Frozen(base),
            (Self::Program(_), _, _) => self,
            _ => Self::Other,
        }
    }
}

fn scan(bytes: &[u8], source: bool) -> Result<usize, String> {
    let mut stack: Vec<(u8, Path)> = Vec::new();
    let mut peak = 0;
    let mut start = None;
    let mut escaped = false;
    let mut string = &bytes[..0];
    let mut key = &bytes[..0];
    for (i, &byte) in bytes.iter().enumerate() {
        if let Some(begin) = start {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                string = &bytes[begin..=i];
                start = None;
            }
            continue;
        }
        match byte {
            b'"' => start = Some(i),
            b':' => key = string,
            b'{' | b'[' => {
                let path = match stack.last() {
                    None if source => Path::Program(0),
                    None if byte == b'{' => Path::Root,
                    None => Path::Other,
                    Some((_, parent)) => parent.child(key, byte, stack.len()),
                };
                key = &bytes[..0];
                let depth = stack.len() + 1;
                let permitted = match path {
                    Path::Program(base) => base <= 32 && depth - base <= SOURCE_DEPTH,
                    Path::Frozen(base) => depth - base < FIELD_DEPTH,
                    _ => depth <= ENVELOPE_DEPTH,
                };
                if !permitted { return Err("source packet envelope depth limit".into()); }
                peak = peak.max(depth);
                stack.push((if byte == b'{' { b'}' } else { b']' }, path));
            }
            b'}' | b']' => {
                if stack.pop().map(|(close, _)| close) != Some(byte) {
                    return Err("invalid source packet nesting".into());
                }
            }
            _ => {}
        }
    }
    if start.is_some() || !stack.is_empty() { return Err("invalid source packet nesting".into()); }
    Ok(peak)
}

pub(crate) fn check_packet(bytes: &[u8]) -> Result<usize, String> {
    if bytes.len() > crate::registry::MAX_VIEW_BYTES {
        return Err("source packet byte limit".into());
    }
    scan(bytes, false)
}

pub(crate) fn decode<T: DeserializeOwned + Send>(bytes: &[u8]) -> Result<T, String> {
    parse(bytes, check_packet(bytes)?)
}

pub(crate) fn decode_source<T: DeserializeOwned + Send>(bytes: &[u8]) -> Result<T, String> {
    if bytes.len() > crate::core::MAX_BYTES { return Err("core module exceeds byte limit".into()); }
    parse(bytes, scan(bytes, true)?)
}

fn parse<T: DeserializeOwned + Send>(bytes: &[u8], peak: usize) -> Result<T, String> {
    let read = || {
        let mut parser = serde_json::Deserializer::from_slice(bytes);
        // All inputs have passed the scanner, even on the small-stack path.
        parser.disable_recursion_limit();
        let value = T::deserialize(&mut parser).map_err(|e| e.to_string())?;
        parser.end().map_err(|e| e.to_string())?;
        Ok(value)
    };
    // Recursive derive visitors can consume several times more stack in
    // debug builds. Avoid spawning anything for ordinary shallow packets.
    #[cfg(not(target_arch = "wasm32"))]
    if peak >= FIELD_DEPTH {
        return std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(16 * 1024 * 1024)
                .spawn_scoped(scope, read)
                .map_err(|e| e.to_string())?
                .join()
                .map_err(|_| "source packet decoder panicked".to_string())?
        });
    }
    #[cfg(target_arch = "wasm32")]
    let _ = peak;
    read()
}

struct Seed {
    remaining: usize,
    selected: bool,
}
impl Seed {
    fn field(remaining: usize) -> Self {
        Self { remaining, selected: false }
    }
}
struct Bounded(Value);
impl<'de> DeserializeSeed<'de> for Seed {
    type Value = Value;
    fn deserialize<D: Deserializer<'de>>(self, input: D) -> Result<Value, D::Error> {
        if self.remaining == 0 {
            return Err(D::Error::custom("JSON field depth limit"));
        }
        input.deserialize_any(self)
    }
}
impl<'de> Visitor<'de> for Seed {
    type Value = Value;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a bounded JSON value")
    }
    fn visit_bool<E: Error>(self, v: bool) -> Result<Value, E> {
        Ok(Value::Bool(v))
    }
    fn visit_i64<E: Error>(self, v: i64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_u64<E: Error>(self, v: u64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_f64<E: Error>(self, v: f64) -> Result<Value, E> {
        serde_json::Number::from_f64(v)
            .map(Value::Number)
            .ok_or_else(|| E::custom("non-finite JSON number"))
    }
    fn visit_str<E: Error>(self, v: &str) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_string<E: Error>(self, v: String) -> Result<Value, E> {
        Ok(Value::String(v))
    }
    fn visit_unit<E: Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_none<E: Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_some<D: Deserializer<'de>>(self, input: D) -> Result<Value, D::Error> {
        self.deserialize(input)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut input: A) -> Result<Value, A::Error> {
        let mut values = Vec::new();
        while let Some(value) = input.next_element_seed(Seed::field(self.remaining - 1))? {
            values.push(value);
        }
        Ok(Value::Array(values))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut input: A) -> Result<Value, A::Error> {
        let mut values = serde_json::Map::new();
        while let Some(name) = input.next_key::<String>()? {
            // Only the program of a selected module gets the executable
            // allowance. The module object itself consumed one container.
            let remaining = if self.selected && name == "program" {
                SOURCE_DEPTH
            } else {
                self.remaining - 1
            };
            values.insert(name, input.next_value_seed(Seed::field(remaining))?);
        }
        Ok(Value::Object(values))
    }
}
impl<'de> Deserialize<'de> for Bounded {
    fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        Seed::field(FIELD_DEPTH).deserialize(input).map(Self)
    }
}

// Unlike knowledge values this field is subsequently re-admitted as a
// complete CheckedModule. Allow a scalar leaf below the last container.
pub(crate) fn selected<'de, D: Deserializer<'de>>(input: D) -> Result<Value, D::Error> {
    Seed { remaining: FIELD_DEPTH, selected: true }.deserialize(input)
}
pub(crate) fn value<'de, D: Deserializer<'de>>(input: D) -> Result<Value, D::Error> {
    Seed::field(FIELD_DEPTH).deserialize(input)
}
pub(crate) fn values<'de, D: Deserializer<'de>>(input: D) -> Result<Vec<Value>, D::Error> {
    Vec::<Bounded>::deserialize(input).map(|values| values.into_iter().map(|v| v.0).collect())
}
pub(crate) fn parameters<'de, D: Deserializer<'de>>(
    input: D,
) -> Result<BTreeMap<String, Value>, D::Error> {
    BTreeMap::<String, Bounded>::deserialize(input)
        .map(|values| values.into_iter().map(|(k, v)| (k, v.0)).collect())
}
