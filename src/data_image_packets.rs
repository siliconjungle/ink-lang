//! Bounded CLI packet loading. A packet carries proposals, never checked seals.
use crate::{core::CheckedModule, LangResult};
use serde::Deserialize;
use std::{io::Read, path::Path};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Packet { schema: u32, checking_fuel: u64, images: Vec<Image> }
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Image { function: String, path: Vec<usize>, generator_source: String, entry: String }

pub fn load(module: &CheckedModule, path: &Path) -> LangResult<ink_core::data_images::CheckedImages> {
    let mut bytes = vec![];
    std::fs::File::open(path).map_err(|e| e.to_string())?.take(4_000_001).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
    if bytes.len() > 4_000_000 { return Err("data image packet byte budget".into()); }
    let packet: Packet = serde_json::from_slice(&bytes).map_err(|e|e.to_string())?;
    if packet.schema != 1 || packet.images.is_empty() || packet.images.len() > 64
        || packet.checking_fuel == 0 || packet.checking_fuel > 10_000_000 {
        return Err("data image packet schema/budget".into());
    }
    let directory = path.parent().unwrap_or(Path::new("."));
    let mut requests = vec![];
    for image in packet.images {
        if image.path.len() > 64 || image.generator_source.len() > 4096 {
            return Err("data image packet path budget".into());
        }
        let loaded = crate::modules::load(&directory.join(&image.generator_source))?;
        let generator = CheckedModule::from_source(loaded.program)?;
        requests.push(ink_core::data_images::Request { function: image.function, path: image.path,
            generator, entry: image.entry });
    }
    ink_core::data_images::check(module, requests, packet.checking_fuel)
}
