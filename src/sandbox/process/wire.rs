//! Bounded binary IPC over two private pipes. The command is trusted host
//! input. An archive, catalog or checkpoint is a separate opaque byte slot.
use super::bridge::CAP;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{self, Read, Write};

pub(super) const HEADER: usize = 16;
pub(super) const MAX_REPLY: usize = 24 << 20;
pub(super) const ERROR: u32 = 0;
pub(super) const JSON: u32 = 1;
pub(super) const SAVE: u32 = 2;
const MAGIC: [u8; 4] = *b"IKW1";

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

/// Serialize host input by reference. Dynamic values may originate in a
/// client, so never clone the tree or build an unbounded escaped string.
#[derive(Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub(super) enum Call<'a> {
    Propose {
        entry: &'a str,
        arguments: &'a Value,
    },
    Step {
        inputs: &'a BTreeMap<String, Value>,
    },
}

pub(super) fn depth(value: &Value, remaining: usize) -> io::Result<()> {
    let next = remaining
        .checked_sub(1)
        .ok_or_else(|| invalid("worker input depth limit"))?;
    match value {
        Value::Array(items) => items.iter().try_for_each(|v| depth(v, next)),
        Value::Object(items) => items.values().try_for_each(|v| depth(v, next)),
        _ => Ok(()),
    }
}

struct CommandBuffer(Vec<u8>);
impl Write for CommandBuffer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > CAP[0] - self.0.len() {
            return Err(invalid("worker command byte limit"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(super) fn encode(command: impl Serialize) -> super::Result<Vec<u8>> {
    let mut buf = CommandBuffer(Vec::new());
    serde_json::to_writer(&mut buf, &command).map_err(|e| e.to_string())?;
    Ok(buf.0)
}

fn header(fields: [u32; 3]) -> [u8; HEADER] {
    let mut result = [0; HEADER];
    result[..4].copy_from_slice(&MAGIC);
    for (word, n) in result[4..].chunks_exact_mut(4).zip(fields) {
        word.copy_from_slice(&n.to_le_bytes());
    }
    result
}

fn read_header(reader: &mut impl Read) -> io::Result<Option<[u32; 3]>> {
    let mut bytes = [0; HEADER];
    // EOF is clean only between complete messages.
    match reader.read_exact(&mut bytes[..1]) {
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        other => other?,
    }
    reader.read_exact(&mut bytes[1..])?;
    if bytes[..4] != MAGIC {
        return Err(invalid("bad worker protocol version"));
    }
    let mut words = [0; 3];
    for (word, bytes) in words.iter_mut().zip(bytes[4..].chunks_exact(4)) {
        *word = u32::from_le_bytes(bytes.try_into().unwrap());
    }
    Ok(Some(words))
}

pub(super) fn size(lengths: [usize; 3]) -> io::Result<usize> {
    if lengths[0] == 0 || lengths.iter().zip(CAP).any(|(&len, cap)| len > cap) {
        return Err(invalid("worker request slot size limit"));
    }
    Ok(HEADER + lengths.into_iter().sum::<usize>())
}

pub(super) fn read_request(r: &mut impl Read) -> io::Result<Option<[Vec<u8>; 3]>> {
    let Some(lengths) = read_header(r)? else {
        return Ok(None);
    };
    let lengths = lengths.map(|n| n as usize);
    size(lengths)?;
    let mut slots = lengths.map(|n| vec![0; n]);
    for slot in &mut slots {
        r.read_exact(slot)?;
    }
    Ok(Some(slots))
}

pub(super) fn write_request(w: &mut impl Write, slots: &[Vec<u8>; 3]) -> io::Result<()> {
    let lengths = slots.each_ref().map(Vec::len);
    size(lengths)?;
    w.write_all(&header(lengths.map(|n| n as u32)))?;
    for slot in slots {
        w.write_all(slot)?;
    }
    w.flush()
}

fn check_reply(kind: u32, len: usize, cap: usize) -> io::Result<()> {
    if !matches!(kind, ERROR | JSON | SAVE)
        || len > cap.min(MAX_REPLY)
        || kind == ERROR && len > 16384
    {
        return Err(invalid("worker reply kind or byte limit"));
    }
    Ok(())
}

pub(super) fn write_reply(w: &mut impl Write, kind: u32, value: &[u8]) -> io::Result<()> {
    check_reply(kind, value.len(), MAX_REPLY)?;
    w.write_all(&header([kind, value.len() as u32, 0]))?;
    w.write_all(value)?;
    w.flush()
}

pub(super) fn read_reply(r: &mut impl Read, cap: usize) -> io::Result<(u32, Vec<u8>)> {
    let Some([kind, len, 0]) = read_header(r)? else {
        return Err(invalid("closed or invalid worker reply"));
    };
    let n = len as usize;
    check_reply(kind, n, cap)?;
    let mut value = vec![0; n];
    r.read_exact(&mut value)?;
    Ok((kind, value))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn limits_depth_and_escaped_bytes_before_sending() {
        let mut nested = Value::Null;
        for _ in 0..80 {
            nested = Value::Array(vec![nested]);
        }
        assert!(depth(&nested, 64).is_err());
        let text = "\0".repeat(CAP[0] / 6);
        assert!(encode(&text).unwrap_err().contains("byte limit"));
        assert!(encode(&text[..text.len() - 1]).is_ok());
    }
    #[test]
    fn validates_all_sizes_before_reading_a_payload() {
        let mut bytes = vec![];
        let slots = [b"{}".to_vec(), vec![0, 1, 0xff], vec![0, 0]];
        write_request(&mut bytes, &slots).unwrap();
        assert_eq!(read_request(&mut bytes.as_slice()).unwrap().unwrap(), slots);
        assert!(read_request(&mut &[][..]).unwrap().is_none());
        for end in 1..bytes.len() {
            assert!(read_request(&mut &bytes[..end]).is_err());
        }
        bytes[0] = 0;
        assert!(read_request(&mut bytes.as_slice()).is_err());
        for lens in [
            [0, 0, 0],
            [u32::MAX, 0, 0],
            [1, u32::MAX, 0],
            [1, 0, u32::MAX],
        ] {
            let e = read_request(&mut &header(lens)[..]).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::InvalidData);
        }
        for words in [
            [0, 16385, 0],
            [3, 0, 0],
            [1, 0, 9],
            [1, u32::MAX, 0],
            [2, u32::MAX, 0],
        ] {
            assert!(read_reply(&mut &header(words)[..], usize::MAX).is_err());
        }
        let mut sent = vec![];
        write_reply(&mut sent, SAVE, &[1, 2, 3]).unwrap();
        assert!(read_reply(&mut sent.as_slice(), 2).is_err());
        assert_eq!(
            read_reply(&mut sent.as_slice(), 3).unwrap(),
            (SAVE, vec![1, 2, 3])
        );
    }
}
