//! Cache only the output of a checked lowering. A hit cannot create a checked
//! value, choose a plan, supply a descriptor or skip any host packaging step.
use super::{compiler_identity, deflate, hex, inflate, log, publish, settings, DIRECTORY};
use crate::{
    core::CheckedModule,
    optimisation::CheckedSelection,
    state_native::{self, ProjectSource, TableStorage},
    LangResult,
};
use serde::{de::DeserializeOwned, Serialize};
use std::{env, fs, io::Read, path::PathBuf};

const FORMAT: &str = "ink-emissions-v1";
// This is a cache admission limit only. Larger programs still compile normally.
const MAX_BYTES: u64 = 256 << 20;
const HEADER: usize = 64 + 8 + 64;

struct Entry {
    path: PathBuf,
    key: String,
}

impl Entry {
    fn open<K: Serialize>(kind: &str, inputs: impl FnOnce() -> Option<K>) -> Option<Self> {
        let root = PathBuf::from(env::var_os(DIRECTORY).filter(|dir| !dir.is_empty())?);
        let compiler = compiler_identity(&root)?;
        let key = hex(&serde_json::to_vec(&(FORMAT, compiler, kind, settings(), inputs()?)).ok()?);
        let path = root.join(FORMAT).join(kind).join(&key);
        Some(Self { path, key })
    }

    fn read<T: DeserializeOwned>(&self) -> Option<T> {
        let file = fs::File::open(&self.path).ok()?;
        let len = file.metadata().ok()?.len();
        if !(HEADER as u64..=MAX_BYTES).contains(&len) {
            return None;
        }
        let mut record = Vec::with_capacity(len as usize);
        file.take(len + 1).read_to_end(&mut record).ok()?;
        if record.len() as u64 != len || record[..64] != *self.key.as_bytes() {
            return None;
        }
        let size = u64::from_le_bytes(record[64..72].try_into().ok()?);
        let compressed = &record[HEADER..];
        if size > MAX_BYTES || record[72..HEADER] != *hex(compressed).as_bytes() {
            return None;
        }
        let plain = inflate(compressed, size)?;
        serde_json::from_slice(&plain).ok()
    }

    fn store<T: Serialize>(&self, source: &T) -> Option<()> {
        let plain = serde_json::to_vec(source).ok()?;
        let size = plain.len() as u64;
        if size > MAX_BYTES {
            return None;
        }
        let compressed = deflate(&plain)?;
        drop(plain);
        if compressed.len() as u64 + HEADER as u64 > MAX_BYTES {
            return None;
        }
        let mut record = Vec::with_capacity(HEADER + compressed.len());
        record.extend_from_slice(self.key.as_bytes());
        record.extend_from_slice(&size.to_le_bytes());
        record.extend_from_slice(hex(&compressed).as_bytes());
        record.extend_from_slice(&compressed);
        publish(&self.path, &record)
    }
}

/// Scope the lookup to one emission. An invalid or unwritable cache always
/// falls back to the regular lowering. Publish only after it succeeds.
fn lower<T: Serialize + DeserializeOwned, K: Serialize>(
    kind: &str,
    inputs: impl FnOnce() -> Option<K>,
    emit: impl FnOnce() -> LangResult<T>,
) -> LangResult<T> {
    stage(kind, inputs, emit, |_| true)
}

/// Check the emitted program's source hashes against the import walk too.
/// A concurrent edit must not publish under the earlier key.
pub(crate) fn stage<T: Serialize + DeserializeOwned, K: Serialize>(
    kind: &str,
    inputs: impl FnOnce() -> Option<K>,
    emit: impl FnOnce() -> LangResult<T>,
    matches: impl Fn(&T) -> bool,
) -> LangResult<T> {
    let Some(entry) = Entry::open(kind, inputs) else {
        return emit();
    };
    if let Some(value) = entry.read().filter(&matches) {
        log("hit", kind);
        return Ok(value);
    }
    log(
        if entry.path.exists() {
            "damaged"
        } else {
            "miss"
        },
        kind,
    );
    let value = emit()?;
    if matches(&value) && entry.store(&value).is_some() {
        log("stored", kind);
    }
    Ok(value)
}

fn rust_inputs(
    checked: &CheckedModule,
    selected: Option<&CheckedSelection>,
    storage: TableStorage,
) -> Option<serde_json::Value> {
    let selection = match selected {
        Some(s) => Some((
            s.input_module().identity().ok()?,
            s.module().identity().ok()?,
            s.package(),
        )),
        None => None,
    };
    serde_json::to_value((checked.identity().ok()?, selection, format!("{storage:?}"))).ok()
}

/// Lower a standalone Rust source after admission and selection.
pub fn rust_source(
    checked: &CheckedModule,
    selected: Option<&CheckedSelection>,
    storage: TableStorage,
) -> LangResult<String> {
    lower(
        "rust-source",
        || rust_inputs(checked, selected, storage),
        || {
            ink_core::declarations::indexed(
                selected.map_or(checked, |s| s.module()).program(),
                || match selected {
                    Some(s) => state_native::emit_selected_with_table_storage(s, storage),
                    None => state_native::emit_checked_with_table_storage(checked, storage),
                },
            )
        },
    )
}

/// Rust projects and the native and Wasm backends consume the same sources.
/// Initial states, exports and source maps are applied by the caller afterwards.
pub fn rust_project(
    checked: &CheckedModule,
    selected: Option<&CheckedSelection>,
    storage: TableStorage,
) -> LangResult<ProjectSource> {
    lower(
        "rust-project",
        || rust_inputs(checked, selected, storage),
        || {
            ink_core::declarations::indexed(
                selected.map_or(checked, |s| s.module()).program(),
                || match selected {
                    Some(s) => state_native::project_selected(s, storage),
                    None => state_native::project_checked(checked, storage),
                },
            )
        },
    )
}
