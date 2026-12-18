//! Only the embedded, trusted guest is a WebAssembly module. A caller cannot
//! select a replacement VM via its manifest, a working directory or an env var.
use super::{Limits, Usage};
use serde::de::DeserializeOwned;
use std::sync::OnceLock;
use wasmi::{
    CompilationMode, Config, Engine, Instance, Linker, Memory, Module, Store, StoreLimits,
    StoreLimitsBuilder,
};

// A reference constant can duplicate this multi-megabyte image in separate
// code generation units. Give the embedded guest a single storage location.
#[cfg(ink_bundled_guest)]
static GUEST: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ink-guest.wasm"));
#[cfg(not(ink_bundled_guest))]
static GUEST: &[u8] = &[];

pub fn available() -> bool {
    !GUEST.is_empty()
}
pub fn guest_digest() -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(GUEST))
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn export_guest(path: &std::path::Path) -> Result<serde_json::Value, String> {
    use std::io::Write;
    // Parse the embedded compiler and check imports before producing any file.
    trusted_runtime()?;
    let mut file = std::fs::File::create_new(path).map_err(|e| e.to_string())?;
    file.write_all(GUEST)
        .and_then(|()| file.sync_all())
        .map_err(|e| e.to_string())?;
    Ok(serde_json::json!({
        "format":"ink-compiler-guest-v1",
        "guest_sha256":guest_digest(),
        "bytes":GUEST.len(),
        "sources_sha256":option_env!("INK_COMPILER_INPUTS_SHA256"),
        "release_pin":option_env!("INK_COMPILER_GUEST_PIN")
    }))
}

static ENGINE: OnceLock<Result<(Engine, Module), String>> = OnceLock::new();

fn trusted_runtime() -> Result<&'static (Engine, Module), String> {
    ENGINE.get_or_init(||{
        if !available(){return Err("sandbox unavailable: install the wasm32-unknown-unknown target and rebuild Ink with --features bundled-sandbox".into());}
        let mut config=Config::default();
        // Eager translation makes per-entry fuel independent of unrelated prior calls.
        config.consume_fuel(true).compilation_mode(CompilationMode::Eager)
            .set_max_stack_height(2*1024*1024).set_max_recursion_depth(1024).set_max_cached_stacks(1);
        let engine=Engine::new(&config);
        let module=Module::new(&engine,GUEST).map_err(|e|e.to_string())?;
        if module.imports().next().is_some(){return Err("sandbox guest must have zero imports".into());}
        Ok((engine,module))
    }).as_ref().map_err(Clone::clone)
}

pub(super) struct Machine {
    store: Store<StoreLimits>,
    instance: Instance,
    memory: Memory,
}
fn trap(e: wasmi::Error) -> String {
    format!("sandbox execution stopped: {e}")
}
impl Machine {
    pub fn new(limits: &Limits) -> Result<Self, String> {
        let (engine, module) = trusted_runtime()?;
        let policy = StoreLimitsBuilder::new()
            .memory_size(limits.memory_bytes as usize)
            .table_elements(32_768)
            .memories(1)
            .tables(1)
            .instances(1)
            .trap_on_grow_failure(true)
            .build();
        let mut store = Store::new(engine, policy);
        store.limiter(|s| s);
        store.set_fuel(limits.compile_fuel).map_err(trap)?;
        let instance = Linker::<StoreLimits>::new(engine)
            .instantiate_and_start(&mut store, module)
            .map_err(trap)?;
        let memory = instance
            .get_memory(&store, "memory")
            .ok_or("guest has no memory")?;
        Ok(Self {
            store,
            instance,
            memory,
        })
    }
    fn diagnostic(&mut self, error: wasmi::Error) -> String {
        // The allocation counter is independent of the guest heap. Inspect
        // the counter only after an explicit trap and always discard the VM.
        if error.as_trap_code() == Some(wasmi::TrapCode::UnreachableCodeReached) {
            if let Ok(f) = self
                .instance
                .get_typed_func::<(), i32>(&self.store, "remaining")
            {
                if f.call(&mut self.store, ()).ok() == Some(0) {
                    return "sandbox allocation budget exceeded".into();
                }
            }
        }
        trap(error)
    }
    pub fn call<T: DeserializeOwned>(
        &mut self,
        method: &str,
        request: &[u8],
        fuel: u64,
        allocation: u32,
        max_reply: usize,
    ) -> Result<(T, Usage), String> {
        let n = i32::try_from(request.len()).map_err(|_| "input too large")?;
        self.store.set_fuel(fuel).map_err(trap)?;
        let address = self
            .instance
            .get_typed_func::<(i32, i32), i32>(&self.store, "input")
            .map_err(trap)?
            .call(&mut self.store, (n, allocation as i32))
            .map_err(|e| self.diagnostic(e))? as u32;
        self.memory
            .write(&mut self.store, address as usize, request)
            .map_err(|e| e.to_string())?;
        let size = self
            .instance
            .get_typed_func::<(), i32>(&self.store, method)
            .map_err(trap)?
            .call(&mut self.store, ())
            .map_err(|e| self.diagnostic(e))? as u32 as usize;
        if size > max_reply {
            return Err("sandbox output byte limit exceeded".into());
        }
        let address = self
            .instance
            .get_typed_func::<(), i32>(&self.store, "output")
            .map_err(trap)?
            .call(&mut self.store, ())
            .map_err(trap)? as u32 as usize;
        let remaining = self
            .instance
            .get_typed_func::<(), i32>(&self.store, "remaining")
            .map_err(trap)?
            .call(&mut self.store, ())
            .map_err(trap)? as u32;
        let bytes = self
            .memory
            .data(&self.store)
            .get(address..address.checked_add(size).ok_or("sandbox reply overflow")?)
            .ok_or("invalid guest reply range")?;
        let value: Result<T, String> =
            serde_json::from_slice(bytes).map_err(|e| format!("invalid guest reply: {e}"))?;
        let usage = Usage {
            fuel: fuel - self.store.get_fuel().map_err(trap)?,
            allocated: allocation
                .checked_sub(remaining)
                .ok_or("invalid allocation meter")?,
            memory: self.memory.data_size(&self.store),
            reply_bytes: size,
        };
        Ok((value?, usage))
    }
}
