use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> LangResult<Self> {
        static N: AtomicU64 = AtomicU64::new(0);
        for _ in 0..64 {
            let path = std::env::temp_dir().join(format!(
                "ink-report-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("unable to reserve an isolated target directory".into())
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn status(result: LangResult<usize>) -> Value {
    match result {
        Ok(bytes) => json!({"supported":true,"source_bytes":bytes}),
        Err(reason) => json!({"supported":false,"reason":reason}),
    }
}
fn gpu(p: &crate::syntax::Program) -> LangResult<Value> {
    let dir = Scratch::new()?;
    crate::runtime::emit_gpu(p, &dir.0)?;
    let bytes = fs::read(dir.0.join("manifest.json")).map_err(|e| e.to_string())?;
    let manifest: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    Ok(json!({"emitted":true,"functions":manifest["functions"],"abi":manifest["abi"]}))
}
pub fn report(path: &Path) -> LangResult<Value> {
    let loaded = modules::load(path)?;
    let module = crate::core::CheckedModule::from_source(loaded.program)?;
    let rust = status(crate::state_native::emit_checked(&module).map(|code| code.len()));
    let javascript = status(crate::javascript::lower(&module).map(|e| e.javascript.len()));
    let wasm = status(ink_lowering_wasm::lower(&module).map(|e| e.rust.len()));
    let gpu =
        gpu(module.program()).unwrap_or_else(|reason| json!({"emitted":false,"reason":reason}));
    Ok(
        json!({"format":1,"scope":"literal source lowering only","identity":module.identity()?,
        "rust":rust,"javascript":javascript,"wasm32":wasm,"gpu":gpu}),
    )
}
