//! Shared, representation-independent snapshot codec. This module also ships
//! verbatim in generated applications; it has no AST/evaluator dependency.
use num_bigint::{BigInt, Sign};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;

/// Raw binary64 payloads use canonical decimal u64 strings at JSON boundaries.
/// This codec is also embedded verbatim in generated applications.
pub fn f64_bits_from_json(value:&Value)->Result<u64,String> {
    if let Some(bits)=value.get("F64Bits") {
        if value.as_object().is_none_or(|o|o.len()!=1){return Err("expected only F64Bits field".into());}
        let text=bits.as_str().ok_or("F64Bits requires a decimal u64 string")?;
        if text.len()>20{return Err("invalid F64Bits word".into());}
        let parsed=text.parse::<u64>().map_err(|_|"invalid F64Bits word")?;
        if parsed.to_string()!=text{return Err("noncanonical F64Bits word".into());}
        Ok(parsed)
    }else{
        let x=value.as_f64().ok_or("expected binary64 number or F64Bits")?;
        if !x.is_finite(){return Err("finite f64 or explicit F64Bits required".into());}
        Ok(x.to_bits())
    }
}
pub fn f64_bits_to_json(bits:u64)->Value {
    let x=f64::from_bits(bits);
    if x.is_finite(){json!(x)}else{json!({"F64Bits":bits.to_string()})}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Schema {
    Unit,
    Bool,
    U32,
    U64,
    I32,
    F32,
    F64,
    Vector(Box<Schema>, u8),
    Int,
    String,
    Id,
    Record(Vec<(String, Schema)>),
    Bind(String,Box<Schema>),
    Ref(String),
    Enum(Vec<String>),
    List(Box<Schema>),
    Option(Box<Schema>),
    Result(Box<Schema>, Box<Schema>),
}
/// Literal snapshot descriptors, distinct from public value ABI descriptors.
pub fn descriptor(s:&Schema)->Value {
    match s {
        Schema::Bind(n,t)=>json!({"kind":"bind","name":n,"body":descriptor(t)}),
        Schema::Ref(n)=>json!({"kind":"ref","name":n}),
        Schema::Record(fs)=>json!({"kind":"record","fields":fs.iter().map(|(n,t)|json!({"name":n,"type":descriptor(t)})).collect::<Vec<_>>()}),
        Schema::Enum(xs)=>json!({"kind":"enum","variants":xs}),
        Schema::List(t)=>json!({"kind":"list","element":descriptor(t)}),
        Schema::Option(t)=>json!({"kind":"option","element":descriptor(t)}),
        Schema::Result(a,b)=>json!({"kind":"result","ok":descriptor(a),"error":descriptor(b)}),
        Schema::Vector(t,n)=>json!({"kind":"vector","element":descriptor(t),"size":n}),
        _=>json!({"kind":match s {Schema::Unit=>"unit",Schema::Bool=>"bool",Schema::U32=>"u32",Schema::U64=>"u64",Schema::I32=>"i32",Schema::F32=>"f32",Schema::F64=>"f64",Schema::Int=>"int",Schema::String=>"string",Schema::Id=>"id",_=>unreachable!()}}),
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub program: [u8; 32],
    pub schema: [u8; 32],
    pub roots: Vec<(String, Schema, Schema)>,
    pub events: Vec<(String, Schema)>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub commit: u64,
    pub position: u64,
    pub channel: usize,
    pub value: Value,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Logical {
    pub version: u64,
    pub tables: Vec<Vec<(Value, Value)>>,
    pub outbox: Vec<Event>,
}
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub bytes: usize,
    pub values: usize,
    pub depth: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            bytes: 64 * 1024 * 1024,
            values: 1_000_000,
            depth: 128,
        }
    }
}
/// Magnitude bound for one exact integer. Decimal conversion is superlinear,
/// so without it a single large Int in a snapshot takes minutes to hours.
pub const MAX_INT_BYTES: usize = 4096;
const MAGIC: &[u8; 8] = b"VLSTATE\0";
const HEADER: usize = 8 + 2 + 2 + 32 + 32 + 8;
type R<T> = Result<T, String>;
fn u64_bytes(out: &mut Vec<u8>, v: u64) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn count(out: &mut Vec<u8>, n: usize) {
    u64_bytes(out, n as u64);
}
fn raw(out: &mut Vec<u8>, b: &[u8]) {
    count(out, b.len());
    out.extend_from_slice(b);
}
fn tag<'a>(v: &'a Value, name: &str) -> R<&'a Value> {
    let o = v.as_object().ok_or("expected tagged object")?;
    if o.len() != 1 {
        return Err("expected exactly one tag".into());
    }
    o.get(name).ok_or("unexpected value tag".into())
}
fn integer(v: &Value) -> R<BigInt> {
    let s = tag(v, "Int")?.as_str().ok_or("expected Int string")?;
    // Every Int within the bound has fewer than 2.41 decimal digits per byte.
    if s.len() > MAX_INT_BYTES * 5 / 2 + 1 {
        return Err("snapshot Int exceeds size limit".into());
    }
    let n = s.parse::<BigInt>().map_err(|_| "invalid Int")?;
    if n.bits() > 8 * MAX_INT_BYTES as u64 {
        return Err("snapshot Int exceeds size limit".into());
    }
    if n.to_string() != s {
        return Err("noncanonical Int".into());
    }
    Ok(n)
}
fn identifier(v: &Value) -> R<u128> {
    let s = v.as_str().ok_or("expected ID")?;
    if s.len() != 32
        || !s
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("noncanonical ID".into());
    }
    u128::from_str_radix(s, 16).map_err(|e| e.to_string())
}
fn compare(t: &Schema, a: &Value, b: &Value) -> R<Ordering> {
    Ok(match t {
        Schema::Bool=>a.as_bool().ok_or("invalid Bool key")?.cmp(&b.as_bool().ok_or("invalid Bool key")?),
        Schema::I32 => a
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .ok_or("invalid i32 key")?
            .cmp(
                &b.as_i64()
                    .and_then(|n| i32::try_from(n).ok())
                    .ok_or("invalid i32 key")?,
            ),
        Schema::U32 | Schema::U64 => a
            .as_u64()
            .ok_or("invalid key")?
            .cmp(&b.as_u64().ok_or("invalid key")?),
        Schema::String => a
            .as_str()
            .ok_or("invalid key")?
            .as_bytes()
            .cmp(b.as_str().ok_or("invalid key")?.as_bytes()),
        Schema::Id => identifier(a)?.cmp(&identifier(b)?),
        _ => return Err("unsupported snapshot key schema".into()),
    })
}
fn tick(left: &mut usize, depth: usize, limits: Limits) -> R<()> {
    if *left == 0 || depth > limits.depth {
        return Err("snapshot value/depth limit exceeded".into());
    }
    *left -= 1;
    Ok(())
}

// Use one frame per enclosing schema node, even for references and tags.
// The default depth is safe for the codec but can exhaust an engine's call
// stack when the generated Wasm is compiled without optimisations. A list
// contributes only its remaining slice, never a frame for each element.
enum WriteFrame<'s, 'v> {
    Fields(&'s [(String, Schema)], &'v serde_json::Map<String, Value>),
    Items(&'s Schema, &'v [Value]),
    Bind,
    Single,
}

fn binding<'s>(bindings: &[(&str, &'s Schema)], name: &str) -> R<&'s Schema> {
    bindings
        .iter()
        .rev()
        .find(|(n, _)| *n == name)
        .map(|(_, t)| *t)
        .ok_or_else(|| "unbound recursive snapshot schema".into())
}

fn vector_size(inner: &Schema, n: u8) -> R<usize> {
    if !(2..=4).contains(&n) || !matches!(inner, Schema::U32 | Schema::I32 | Schema::F32) {
        return Err("invalid vector schema".into());
    }
    Ok(n as usize)
}

fn encode_value<'s, 'v>(
    mut t: &'s Schema,
    mut v: &'v Value,
    out: &mut Vec<u8>,
    left: &mut usize,
    limits: Limits,
    stack: &mut Vec<WriteFrame<'s, 'v>>,
) -> R<()> {
    use WriteFrame::*;
    debug_assert!(stack.is_empty());
    let mut bindings: Vec<(&str, &Schema)> = Vec::new();
    'visit: loop {
        tick(left, stack.len(), limits)?;
        match t {
            Schema::Bind(name, body) => {
                bindings.push((name, body));
                stack.push(Bind);
                t = body;
                continue;
            }
            Schema::Ref(name) => {
                t = binding(&bindings, name)?;
                stack.push(Single);
                continue;
            }
            Schema::Record(fields) => {
                let obj = v.as_object().ok_or("expected record")?;
                if obj.len() != fields.len() {
                    return Err("record field mismatch".into());
                }
                if let Some(((name, ty), rest)) = fields.split_first() {
                    stack.push(Fields(rest, obj));
                    t = ty;
                    v = obj.get(name).ok_or("missing record field")?;
                    continue;
                }
            }
            Schema::List(inner) => {
                let xs = v.as_array().ok_or("expected List")?;
                if xs.len() > *left {
                    return Err("snapshot value limit exceeded".into());
                }
                count(out, xs.len());
                if let Some((first, rest)) = xs.split_first() {
                    stack.push(Items(inner, rest));
                    t = inner;
                    v = first;
                    continue;
                }
            }
            Schema::Vector(inner, n) => {
                let size = vector_size(inner, *n)?;
                let xs = v.as_array().ok_or("expected vector")?;
                if xs.len() != size {
                    return Err("vector dimension mismatch".into());
                }
                if let Some((first, rest)) = xs.split_first() {
                    stack.push(Items(inner, rest));
                    t = inner;
                    v = first;
                    continue;
                }
            }
            Schema::Option(inner) => {
                if let Ok(x) = tag(v, "Some") {
                    out.push(1);
                    stack.push(Single);
                    t = inner;
                    v = x;
                    continue;
                }
                if !tag(v, "None")?.is_null() {
                    return Err("invalid None".into());
                }
                out.push(0);
            }
            Schema::Result(a, b) => {
                if let Ok(x) = tag(v, "Ok") {
                    out.push(0);
                    t = a;
                    v = x;
                } else {
                    out.push(1);
                    t = b;
                    v = tag(v, "Err")?;
                }
                stack.push(Single);
                continue;
            }
            Schema::Unit => {
                if !v.is_null() {
                    return Err("expected Unit".into());
                }
            }
            Schema::Bool => out.push(v.as_bool().ok_or("expected Bool")? as u8),
            Schema::U32 => out.extend_from_slice(
                &u32::try_from(v.as_u64().ok_or("expected u32")?)
                    .map_err(|_| "u32 overflow")?
                    .to_le_bytes(),
            ),
            Schema::U64 => u64_bytes(out, v.as_u64().ok_or("expected u64")?),
            Schema::I32 => out.extend_from_slice(
                &i32::try_from(v.as_i64().ok_or("expected i32")?)
                    .map_err(|_| "i32 overflow")?
                    .to_le_bytes(),
            ),
            Schema::F64 => out.extend_from_slice(&f64_bits_from_json(v)?.to_le_bytes()),
            Schema::F32 => {
                let bits = if let Some(b) = v.get("F32Bits") {
                    if v.as_object().is_none_or(|o| o.len() != 1) {
                        return Err("expected only F32Bits field".into());
                    }
                    u32::try_from(b.as_u64().ok_or("expected f32 bits")?)
                        .map_err(|_| "f32 bits overflow")?
                } else {
                    let f = v.as_f64().ok_or("expected f32")? as f32;
                    if !f.is_finite() {
                        return Err("finite f32 or F32Bits required".into());
                    }
                    f.to_bits()
                };
                out.extend_from_slice(&bits.to_le_bytes());
            }
            Schema::Int => {
                let n = integer(v)?;
                let (sign, b) = n.to_bytes_le();
                out.push(match sign {
                    Sign::NoSign => 0,
                    Sign::Plus => 1,
                    Sign::Minus => 2,
                });
                if sign == Sign::NoSign {
                    raw(out, &[])
                } else {
                    raw(out, &b)
                }
            }
            Schema::String => raw(out, v.as_str().ok_or("expected String")?.as_bytes()),
            Schema::Id => out.extend_from_slice(&identifier(v)?.to_le_bytes()),
            Schema::Enum(names) => {
                let s = v.as_str().ok_or("expected enum string")?;
                let index = names
                    .iter()
                    .position(|n| n == s)
                    .ok_or("unknown enum variant")?;
                out.extend_from_slice(&(index as u32).to_le_bytes());
            }
        }
        // The recursive wire contract checks bytes after a node completes,
        // before visiting its siblings. Finishing a parent appends no bytes.
        if out.len() > limits.bytes {
            return Err("snapshot byte limit exceeded".into());
        }
        loop {
            match stack.last_mut() {
                Some(Fields(fields, obj)) if !fields.is_empty() => {
                    let (name, ty) = &fields[0];
                    *fields = &fields[1..];
                    t = ty;
                    v = obj.get(name).ok_or("missing record field")?;
                    continue 'visit;
                }
                Some(Items(inner, xs)) if !xs.is_empty() => {
                    t = inner;
                    v = &xs[0];
                    *xs = &xs[1..];
                    continue 'visit;
                }
                Some(Bind) => {
                    bindings.pop();
                }
                None => return Ok(()),
                _ => {}
            }
            stack.pop();
        }
    }
}

// Move a decoded payload into its tag directly. Serializing the entire
// nested value again here would copy every descendant once per ancestor.
fn tagged(name: &str, payload: Value) -> Value {
    let mut object = serde_json::Map::new();
    object.insert(name.to_owned(), payload);
    Value::Object(object)
}

// A frame owns only the partially assembled value along the active path.
// Resolve recursive references from the innermost live binding.
enum ReadFrame<'s> {
    Fields(&'s [(String, Schema)], serde_json::Map<String, Value>),
    Items(&'s Schema, usize, Vec<Value>),
    Bind,
    Ref,
    Tag(&'static str),
}
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    left: usize,
    limits: Limits,
}
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> R<&'a [u8]> {
        let end = self.at.checked_add(n).ok_or("snapshot length overflow")?;
        let b = self.bytes.get(self.at..end).ok_or("truncated snapshot")?;
        self.at = end;
        Ok(b)
    }
    fn byte(&mut self) -> R<u8> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> R<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> R<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn len(&mut self) -> R<usize> {
        usize::try_from(self.u64()?).map_err(|_| "snapshot length not addressable".into())
    }
    fn sequence(&mut self) -> R<usize> {
        let n = self.len()?;
        if n > self.left {
            return Err("snapshot value limit exceeded".into());
        }
        Ok(n)
    }
    fn raw(&mut self) -> R<&'a [u8]> {
        let n = self.len()?;
        self.take(n)
    }
    fn value<'s>(&mut self, mut t: &'s Schema, stack: &mut Vec<ReadFrame<'s>>) -> R<Value> {
        use ReadFrame::*;
        debug_assert!(stack.is_empty());
        let mut bindings: Vec<(&str, &Schema)> = Vec::new();
        'visit: loop {
            tick(&mut self.left, stack.len(), self.limits)?;
            let mut value = match t {
                Schema::Bind(name, body) => {
                    bindings.push((name, body));
                    stack.push(Bind);
                    t = body;
                    continue;
                }
                Schema::Ref(name) => {
                    t = binding(&bindings, name)?;
                    stack.push(Ref);
                    continue;
                }
                Schema::Vector(inner, n) => {
                    let n = vector_size(inner, *n)?;
                    stack.push(Items(inner, n, Vec::with_capacity(n)));
                    t = inner;
                    continue;
                }
                Schema::List(inner) => {
                    let n = self.sequence()?;
                    if n != 0 {
                        stack.push(Items(inner, n, Vec::with_capacity(n.min(16))));
                        t = inner;
                        continue;
                    }
                    Value::Array(Vec::new())
                }
                Schema::Record(fields) => {
                    if let Some((_, ty)) = fields.first() {
                        stack.push(Fields(fields, serde_json::Map::new()));
                        t = ty;
                        continue;
                    }
                    Value::Object(serde_json::Map::new())
                }
                Schema::Option(inner) => match self.byte()? {
                    0 => tagged("None", Value::Null),
                    1 => {
                        stack.push(Tag("Some"));
                        t = inner;
                        continue;
                    }
                    _ => return Err("invalid Option tag".into()),
                },
                Schema::Result(a, b) => {
                    let (name, inner) = match self.byte()? {
                        0 => ("Ok", a),
                        1 => ("Err", b),
                        _ => return Err("invalid Result tag".into()),
                    };
                    stack.push(Tag(name));
                    t = inner;
                    continue;
                }
                Schema::Unit => Value::Null,
                Schema::Bool => match self.byte()? {
                    0 => Value::Bool(false),
                    1 => Value::Bool(true),
                    _ => return Err("invalid Bool tag".into()),
                },
                Schema::U32 => Value::from(self.u32()?),
                Schema::U64 => Value::from(self.u64()?),
                Schema::I32 => Value::from(self.u32()? as i32),
                Schema::F64 => f64_bits_to_json(self.u64()?),
                Schema::F32 => {
                    let bits = self.u32()?;
                    let f = f32::from_bits(bits);
                    if f.is_finite() {
                        Value::from(f)
                    } else {
                        json!({"F32Bits":bits})
                    }
                }
                Schema::Int => {
                    let sign = self.byte()?;
                    let bytes = self.raw()?;
                    if bytes.len() > MAX_INT_BYTES {
                        return Err("snapshot Int exceeds size limit".into());
                    }
                    let sign = match sign {
                        0 if bytes.is_empty() => Sign::NoSign,
                        1 if !bytes.is_empty() && bytes.last() != Some(&0) => Sign::Plus,
                        2 if !bytes.is_empty() && bytes.last() != Some(&0) => Sign::Minus,
                        _ => return Err("noncanonical signed integer".into()),
                    };
                    json!({"Int":BigInt::from_bytes_le(sign,bytes).to_string()})
                }
                Schema::String => Value::String(
                    std::str::from_utf8(self.raw()?)
                        .map_err(|_| "invalid UTF-8")?
                        .to_owned(),
                ),
                Schema::Id => Value::String(format!(
                    "{:032x}",
                    u128::from_le_bytes(self.take(16)?.try_into().unwrap())
                )),
                Schema::Enum(names) => Value::String(
                    names
                        .get(self.u32()? as usize)
                        .ok_or("invalid enum tag")?
                        .clone(),
                ),
            };
            loop {
                match stack.last_mut() {
                    None => return Ok(value),
                    Some(Fields(fields, obj)) => {
                        obj.insert(fields[0].0.clone(), value);
                        *fields = &fields[1..];
                        if let Some((_, ty)) = fields.first() {
                            t = ty;
                            continue 'visit;
                        }
                        value = Value::Object(std::mem::take(obj));
                    }
                    Some(Items(inner, n, xs)) => {
                        xs.push(value);
                        if xs.len() < *n {
                            t = inner;
                            continue 'visit;
                        }
                        value = Value::Array(std::mem::take(xs));
                    }
                    Some(Tag(name)) => value = tagged(name, value),
                    Some(Bind) => {
                        bindings.pop();
                    }
                    Some(Ref) => {}
                }
                stack.pop();
            }
        }
    }
}
fn event_order(e: &Event, version: u64, prior: Option<(u64, u64)>) -> R<()> {
    if e.commit == 0 || e.commit > version || prior.is_some_and(|p| p >= (e.commit, e.position)) {
        return Err("invalid snapshot event sequence".into());
    }
    Ok(())
}
fn table_rows(
    kt: &Schema,
    vt: &Schema,
    rows: &[(Value, Value)],
    out: &mut Vec<u8>,
    left: &mut usize,
    limits: Limits,
) -> R<()> {
    if rows.len() > *left / 2 {
        return Err("snapshot row limit exceeded".into());
    }
    count(out, rows.len());
    let mut prior = None;
    let mut stack = Vec::new();
    for (k, v) in rows {
        if let Some(before) = prior {
            if compare(kt, before, k)? != Ordering::Less {
                return Err("snapshot keys must be strictly ordered".into());
            }
        }
        encode_value(kt, k, out, left, limits, &mut stack)?;
        encode_value(vt, v, out, left, limits, &mut stack)?;
        prior = Some(k);
    }
    Ok(())
}
/// Canonical raw table identity, including float payloads and signed zero.
pub fn table_bytes(
    kt: &Schema,
    vt: &Schema,
    rows: &[(Value, Value)],
    limits: Limits,
) -> R<Vec<u8>> {
    let mut out = vec![];
    let mut left = limits.values;
    table_rows(kt, vt, rows, &mut out, &mut left, limits)?;
    if out.len() > limits.bytes {
        return Err("snapshot byte limit exceeded".into());
    }
    Ok(out)
}
pub fn encode(layout: &Layout, s: &Logical, limits: Limits) -> R<Vec<u8>> {
    if s.tables.len() != layout.roots.len() {
        return Err("snapshot root count mismatch".into());
    }
    // Write into the final allocation. During traversal keep the historical
    // payload-only check, then count the complete header and checksum below.
    let payload_limits = Limits {
        bytes: limits.bytes.saturating_add(HEADER),
        ..limits
    };
    let mut out = Vec::with_capacity(HEADER + 16 + 32);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&layout.program);
    out.extend_from_slice(&layout.schema);
    u64_bytes(&mut out, 0);
    debug_assert_eq!(out.len(), HEADER);
    let mut left = limits.values;
    u64_bytes(&mut out, s.version);
    for (rows, (_, kt, vt)) in s.tables.iter().zip(&layout.roots) {
        table_rows(kt, vt, rows, &mut out, &mut left, payload_limits)?;
    }
    count(&mut out, s.outbox.len());
    let mut prior = None;
    let mut stack = Vec::new();
    for e in &s.outbox {
        event_order(e, s.version, prior)?;
        let (_, t) = layout
            .events
            .get(e.channel)
            .ok_or("unknown event channel")?;
        u64_bytes(&mut out, e.commit);
        u64_bytes(&mut out, e.position);
        out.extend_from_slice(&(e.channel as u32).to_le_bytes());
        encode_value(t, &e.value, &mut out, &mut left, payload_limits, &mut stack)?;
        prior = Some((e.commit, e.position));
    }
    if out.len().checked_add(32).is_none_or(|n| n > limits.bytes) {
        return Err("snapshot byte limit exceeded".into());
    }
    let length = (out.len() - HEADER) as u64;
    out[HEADER - 8..HEADER].copy_from_slice(&length.to_le_bytes());
    let digest = Sha256::digest(&out);
    out.extend_from_slice(&digest);
    Ok(out)
}
pub fn decode(layout: &Layout, bytes: &[u8], limits: Limits) -> R<Logical> {
    if bytes.len() > limits.bytes || bytes.len() < HEADER + 32 {
        return Err("snapshot byte length invalid".into());
    }
    if &bytes[..8] != MAGIC || bytes[8..12] != [1, 0, 1, 0] {
        return Err("snapshot format or semantics version mismatch".into());
    }
    if bytes[12..44] != layout.program || bytes[44..76] != layout.schema {
        return Err("snapshot program or schema identity mismatch".into());
    }
    let n = usize::try_from(u64::from_le_bytes(bytes[76..84].try_into().unwrap()))
        .map_err(|_| "snapshot length not addressable")?;
    if HEADER.checked_add(n).and_then(|v| v.checked_add(32)) != Some(bytes.len()) {
        return Err("snapshot payload length mismatch".into());
    }
    let end = bytes.len() - 32;
    if Sha256::digest(&bytes[..end]).as_slice() != &bytes[end..] {
        return Err("snapshot integrity check failed".into());
    }
    let mut stack = Vec::new();
    let mut r = Reader {
        bytes: &bytes[HEADER..end],
        at: 0,
        left: limits.values,
        limits,
    };
    let version = r.u64()?;
    let mut tables = Vec::with_capacity(layout.roots.len());
    for (_, kt, vt) in &layout.roots {
        let n = r.sequence()?;
        if n > r.left / 2 {
            return Err("snapshot row limit exceeded".into());
        }
        // The count is untrusted. Reserve at most 64 KiB worth of rows until
        // the entries are decoded, even when the table claims to be larger.
        let initial = n.min((64 << 10) / std::mem::size_of::<(Value, Value)>());
        let mut rows: Vec<(Value, Value)> = Vec::with_capacity(initial);
        for _ in 0..n {
            let k = r.value(kt, &mut stack)?;
            let v = r.value(vt, &mut stack)?;
            if let Some((prior, _)) = rows.last() {
                if compare(kt, prior, &k)? != Ordering::Less {
                    return Err("duplicate or unordered snapshot key".into());
                }
            }
            rows.push((k, v));
        }
        tables.push(rows);
    }
    let n = r.sequence()?;
    let mut outbox = vec![];
    let mut prior = None;
    for _ in 0..n {
        let commit = r.u64()?;
        let position = r.u64()?;
        let channel = r.u32()? as usize;
        let (_, t) = layout
            .events
            .get(channel)
            .ok_or("unknown snapshot event channel")?;
        let value = r.value(t, &mut stack)?;
        let e = Event {
            commit,
            position,
            channel,
            value,
        };
        event_order(&e, version, prior)?;
        prior = Some((commit, position));
        outbox.push(e);
    }
    if r.at != r.bytes.len() {
        return Err("trailing snapshot payload".into());
    }
    Ok(Logical {
        version,
        tables,
        outbox,
    })
}

#[cfg(test)]
mod recursive_schema_tests {
    use super::*;
    fn node(next:Schema)->Schema {Schema::Record(vec![("value".into(),Schema::U64),("next".into(),Schema::Option(Box::new(next)))])}
    fn layout(value:Schema)->Layout {Layout{program:[1;32],schema:[2;32],roots:vec![("Rows".into(),Schema::U64,value)],events:vec![]}}
    #[test]
    fn recursive_schema_preserves_wire_bytes_and_rejects_truncation() {
        let bound=layout(Schema::Bind("Node".into(),Box::new(node(Schema::Ref("Node".into())))));
        let unrolled=layout(node(node(Schema::Unit)));
        let logical=Logical{version:4,tables:vec![vec![(json!(3),json!({"value":7,"next":{"Some":{"value":9,"next":{"None":null}}}}))]],outbox:vec![]};
        let bytes=encode(&bound,&logical,Limits::default()).unwrap();
        assert_eq!(bytes,encode(&unrolled,&logical,Limits::default()).unwrap());
        assert_eq!(logical,decode(&bound,&bytes,Limits::default()).unwrap());
        assert!(decode(&bound,&bytes[..bytes.len()-1],Limits::default()).is_err());
        assert!(decode(&bound,&bytes,Limits{depth:3,..Limits::default()}).unwrap_err().contains("depth"));
    }
    #[test]
    fn schema_references_cannot_escape_or_loop_without_consuming_budget() {
        let logical=Logical{version:0,tables:vec![vec![(json!(0),Value::Null)]],outbox:vec![]};
        assert!(encode(&layout(Schema::Ref("Missing".into())),&logical,Limits::default()).unwrap_err().contains("unbound"));
        let cyclic=layout(Schema::Bind("X".into(),Box::new(Schema::Ref("X".into()))));
        assert!(encode(&cyclic,&logical,Limits{depth:8,..Limits::default()}).unwrap_err().contains("depth"));
    }
}
