//! Built from trusted distribution sources once. Package parsing, linking,
//! checking, evaluation and restore all execute *inside* the metered instance.
#![cfg(target_arch = "wasm32")]
#[allow(dead_code)]
#[path = "../../../src/modules.rs"]
mod modules;
#[allow(dead_code, unused_imports)]
#[path = "../../../src/packages/mod.rs"]
mod packages;
#[path = "../../../src/sandbox/protocol.rs"]
mod protocol;

use ink_core::{
    action_ir::CheckedActions, core::CheckedModule, effects::CheckedEffects, eval,
    stateful::Runtime, LangResult,
};
use protocol::*;
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::RefCell,
    collections::BTreeMap,
    sync::atomic::{AtomicUsize, Ordering},
};

/// Charge cumulative allocation requests, independently from the host memory
/// high-water limit. Reallocation charges the new requested size. No refunds.
static ALLOWANCE: AtomicUsize = AtomicUsize::new(usize::MAX);
struct Meter;
fn charge(n: usize) {
    if ALLOWANCE
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| v.checked_sub(n))
        .is_err()
    {
        ALLOWANCE.store(0, Ordering::Relaxed);
        core::arch::wasm32::unreachable();
    }
}
// SAFETY: forward all pointers and layouts unchanged to the system allocator.
// The counter does not allocate. A refusal traps and discards this instance.
unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        charge(l.size());
        System.alloc(l)
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        charge(l.size());
        System.alloc_zeroed(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        System.dealloc(p, l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        charge(n);
        System.realloc(p, l, n)
    }
}
#[global_allocator]
static METER: Meter = Meter;

struct Program {
    runtime: Option<Runtime>,
    module: CheckedModule,
    ids: BTreeMap<String, String>,
    entries: BTreeMap<String, Entry>,
}
thread_local! {
    static LOADED:RefCell<Option<Program>>=const{RefCell::new(None)};
    static BUFFER:RefCell<Vec<u8>>=const{RefCell::new(Vec::new())};
}
#[no_mangle]
pub extern "C" fn remaining() -> u32 {
    ALLOWANCE.load(Ordering::Relaxed) as u32
}
#[no_mangle]
pub extern "C" fn input(bytes: u32, budget: u32) -> u32 {
    ALLOWANCE.store(budget as usize, Ordering::Relaxed);
    BUFFER.with_borrow_mut(|buf| {
        buf.resize(bytes as usize, 0);
        buf.as_mut_ptr() as u32
    })
}
#[no_mangle]
pub extern "C" fn output() -> u32 {
    BUFFER.with_borrow(|b| b.as_ptr() as u32)
}
#[no_mangle]
pub extern "C" fn prepare() -> u32 {
    exchange(|bytes| check(bytes, None))
}
#[no_mangle]
pub extern "C" fn prepare_link() -> u32 {
    exchange(|bytes| {
        let mut boundary = Boundary::default();
        let report = check(bytes, Some(&mut boundary))?;
        Ok((report, boundary))
    })
}
#[no_mangle]
pub extern "C" fn invoke() -> u32 {
    exchange(|bytes| {
        let request = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        LOADED.with_borrow_mut(|p| p.as_mut().ok_or("missing checked package")?.invoke(request))
    })
}

fn exchange<T: serde::Serialize>(f: impl FnOnce(&[u8]) -> LangResult<T>) -> u32 {
    BUFFER.with_borrow_mut(|buf| {
        let result = f(buf);
        buf.clear();
        serde_json::to_writer(&mut *buf, &result).expect("serializable reply");
        buf.len() as u32
    })
}
// Walk the actual linked record definitions, including fields in dependencies.
// Local mutable collections cannot be represented by the value transport.
fn transferable(name: &str, module: &CheckedModule) -> LangResult<bool> {
    use ink_core::core::Type;
    let p = module.program();
    let (params, result) = p
        .functions
        .iter()
        .find(|f| f.name == name)
        .map(|f| (&f.params, &f.result))
        .or_else(|| {
            p.actions
                .iter()
                .find(|a| a.name == name)
                .map(|a| (&a.params, &a.result))
        })
        .ok_or("missing linked entry")?;
    let mut pending = vec![result];
    pending.extend(params.iter().map(|(_, t)| t));
    let mut visited = std::collections::BTreeSet::new();
    while let Some(t) = pending.pop() {
        match t {
            Type::Named(n) if visited.insert(n) => {
                if let Some(fields) = p.records.get(n) {
                    pending.extend(fields.iter().map(|(_, t)| t));
                }
            }
            Type::List(t) | Type::Vector(t, _) | Type::Option(t) => pending.push(t),
            Type::Result(a, b) => pending.extend([a.as_ref(), b.as_ref()]),
            Type::Table(..) | Type::Buffer(..) | Type::Map(..) | Type::Unknown => return Ok(false),
            _ => {}
        }
    }
    Ok(true)
}
fn check(bytes: &[u8], mut boundary: Option<&mut Boundary>) -> LangResult<Report> {
    let archive: packages::Archive = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let (loaded, interfaces) = archive.compile(modules::ModuleLimits::RESTRICTED)?;
    let api = &interfaces[&archive.root.manifest.name];
    if let Some(out) = boundary.as_deref_mut() {
        out.apis = interfaces
            .iter()
            .map(|(name, i)| (name.clone(), i.api_sha256.clone()))
            .collect();
    }
    let mut ids = BTreeMap::new();
    for file in &loaded.files {
        for decl in &file.declarations {
            if !matches!(decl.kind.as_str(), "state" | "event" | "keep") {
                continue;
            }
            let id = file
                .path
                .to_str()
                .and_then(|s| s.split_once('/'))
                .and_then(|(owner, path)| {
                    let m = &archive.unit(owner).ok()?.manifest;
                    (m.entry == path && m.exports.contains(&decl.name))
                        .then(|| m.type_id(&decl.name))
                })
                .unwrap_or_else(|| format!("private:{}:{}", file.module, decl.name));
            if ids.insert(decl.linked.clone(), id).is_some() {
                return Err("ambiguous state or event name".into());
            }
        }
    }
    let module = CheckedModule::from_source(loaded.program)?;
    let effects = CheckedEffects::derive(&CheckedActions::elaborate_with_frozen_roots(&module)?)?;
    let mut entries = BTreeMap::new();
    for (name, symbol) in &api.exports {
        let mut requires = Rights::default();
        match symbol.kind.as_str() {
            "fn" => {}
            "change" | "query" => {
                let access = &effects
                    .action(name)
                    .ok_or("missing checked effects")?
                    .access;
                let resolve = |s: &String| {
                    ids.get(s)
                        .cloned()
                        .ok_or_else(|| format!("unmapped action effect {s}"))
                };
                requires.reads = access
                    .reads
                    .iter()
                    .map(resolve)
                    .collect::<LangResult<_>>()?;
                requires.writes = access
                    .writes
                    .iter()
                    .map(resolve)
                    .collect::<LangResult<_>>()?;
                requires.emits = access
                    .emits
                    .iter()
                    .map(resolve)
                    .collect::<LangResult<_>>()?;
            }
            _ => continue,
        }
        if let Some(out) = boundary.as_deref_mut() {
            if transferable(name, &module)? {
                out.calls.insert(
                    name.clone(),
                    Signature {
                        params: symbol.params.clone(),
                        result: symbol.result.clone().ok_or("missing checked result")?,
                    },
                );
            }
        }
        entries.insert(
            name.clone(),
            Entry {
                kind: symbol.kind.clone(),
                requires,
            },
        );
    }
    let report = Report {
        format: 1,
        name: api.name.clone(),
        package_sha256: archive.identity()?,
        program_sha256: module.identity()?,
        entries: entries.clone(),
    };
    LOADED.with_borrow_mut(|s| {
        *s = Some(Program {
            module,
            runtime: None,
            ids,
            entries,
        })
    });
    Ok(report)
}
impl Program {
    fn invoke(&mut self, request: Request) -> LangResult<Proposal> {
        let Request {
            entry,
            arguments,
            state_limit,
        } = request;
        let declaration = self
            .entries
            .get(&entry)
            .ok_or("entry is private or unsupported")?;
        if declaration.kind == "fn" {
            let p = self.module.program();
            let f = p
                .functions
                .iter()
                .find(|f| f.name == entry)
                .ok_or("missing function")?;
            let args = arguments.as_array().ok_or("expected argument list")?;
            if args.len() != f.params.len() {
                return Err("incorrect arity".into());
            }
            let values = args
                .iter()
                .zip(&f.params)
                .map(|(v, (_, t))| eval::Value::from_program_json(v, t, p))
                .collect::<LangResult<_>>()?;
            let result = eval::call_checked(&self.module, &entry, values, &mut 5_000_000)?.json();
            return Ok(Proposal {
                result,
                committed: false,
                version: 0,
                events: vec![],
                checkpoint: vec![],
            });
        }
        let limits = || ink_core::snapshot_wire::Limits {
            bytes: state_limit as usize,
            values: 100_000,
            depth: 64,
        };
        // This instance belongs to one admitted host session. A rejected
        // proposal or trap discards the whole instance. Only an accepted
        // boundary may be reused without decoding a portable snapshot.
        if self.runtime.is_none() {
            self.runtime = Some(Runtime::from_checked(&self.module)?);
        }
        let state = self.runtime.as_mut().ok_or("missing runtime")?;
        if !state.outbox().is_empty() {
            return Err("unacknowledged incoming events".into());
        }
        let out = state.invoke_json(&entry, &arguments)?;
        let mut events = Vec::new();
        for e in &out.events {
            let channel = self
                .ids
                .get(&e.channel)
                .ok_or("unknown effect channel")?
                .clone();
            events.push(Event {
                commit: e.commit,
                position: e.position,
                channel,
                value: e.value.json(),
            });
        }
        if let Some(e) = events.last() {
            state.acknowledge_through(e.commit, e.position);
        }
        // This acknowledgement becomes visible only if the host validates and
        // atomically accepts the proposed checkpoint and detached events.
        let checkpoint = if out.committed {
            state.checkpoint_portable_with_limits(limits())?
        } else {
            vec![]
        };
        Ok(Proposal {
            result: out.result.json(),
            committed: out.committed,
            version: out.version,
            events,
            checkpoint,
        })
    }
}

#[no_mangle]
pub extern "C" fn validate_state() -> u32 {
    exchange(|bytes| {
        LOADED.with_borrow_mut(|program| {
            let p = program.as_mut().ok_or("no program")?;
            let limits = ink_core::snapshot_wire::Limits {
                bytes: bytes.len(),
                values: 100_000,
                depth: 64,
            };
            let state = Runtime::restore_portable_checked_with_limits(&p.module, bytes, limits)?;
            if !state.outbox().is_empty() {
                return Err("unexpected embedded outbox".into());
            }
            let version = state.version();
            p.runtime = Some(state);
            Ok(version)
        })
    })
}
