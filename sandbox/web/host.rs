//! Build a small host from the same source modules as the CLI. Linking the
//! distribution facade instead would also export the unrelated selection ABI.
#![cfg(target_arch = "wasm32")]
pub use ink_core::LangResult;
mod bridge;
#[allow(dead_code, unused_imports)]
#[path = "../../src/generation/mod.rs"]
mod generation;
#[allow(dead_code)]
#[path = "../../src/modules.rs"]
mod modules;
#[allow(dead_code, unused_imports)]
#[path = "../../src/package_registry/mod.rs"]
mod package_registry;
#[allow(dead_code, unused_imports)]
#[path = "../../src/packages/mod.rs"]
mod packages;
#[allow(dead_code, unused_imports)]
#[path = "../../src/portable/mod.rs"]
mod portable;
#[allow(dead_code, unused_imports)]
#[path = "../../src/sandbox/mod.rs"]
mod sandbox;
