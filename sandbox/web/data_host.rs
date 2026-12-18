//! Import-free data verifier. Only the trusted application's own schemas and
//! signed catalog policy are accepted. There is no package execution command.
#![cfg(target_arch = "wasm32")]
pub use ink_core::LangResult;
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
// The full portable library exposes migration sessions. The reader never
// references them and is built with the guest disabled.
mod abi;
mod authority;
mod delivery;
#[allow(dead_code, unused_imports)]
#[path = "../../src/sandbox/mod.rs"]
mod sandbox;

use package_registry::{data, Trust};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::io::{self, Write};

type Result<T> = LangResult<T>;
const CAP: [usize; 3] = [1 << 20, 16 << 20, 16 << 20];

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    ConfigureData {
        trust: Trust,
    },
    Catalog {
        previous_signature: Option<String>,
        #[serde(default)]
        offline: bool,
    },
    Rotate {
        previous_signature: Option<String>,
        previous_bytes: usize,
    },
    ReadData {
        pin: Option<String>,
        document: bool,
    },
    Transfer {
        pin: String,
        roots: Vec<String>,
        preflight: bool,
    },
}
#[derive(Default)]
struct Host {
    registry: authority::Registry,
    profile: Option<data::Profile>,
}
enum Reply {
    Json(Vec<u8>),
    Save(Vec<u8>),
}

struct Bounded(Vec<u8>);
impl Write for Bounded {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > (24 << 20) - self.0.len() {
            return Err(io::Error::other("data reader response limit"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn encoded(value: impl Serialize) -> Result<Reply> {
    let mut bytes = Bounded(vec![]);
    serde_json::to_writer(&mut bytes, &value).map_err(|e| e.to_string())?;
    Ok(Reply::Json(bytes.0))
}
#[derive(Serialize)]
struct Values {
    receipt: package_registry::Receipt,
    items: Vec<data::Item>,
}

impl Host {
    fn handle(&mut self, request: &[u8], payload: &[u8], aux: &[u8], now: u64) -> Result<Reply> {
        let command: Command = serde_json::from_slice(request).map_err(|e| e.to_string())?;
        if now < self.registry.observed {
            self.registry.expires = 0;
            return Err("registry clock moved backwards".into());
        }
        self.registry.observed = now;
        match command {
            Command::ConfigureData { trust } => {
                if self.profile.is_some() || trust.signature_workers != 1 {
                    return Err(
                        "expected one immutable data reader policy and one signature worker".into(),
                    );
                }
                trust.validate()?;
                self.profile = Some(data::Profile::from_interface(aux, payload)?);
                self.registry.trust = Some(trust);
                encoded(json!({"format":1,"local":false,"data_only":true}))
            }
            Command::Catalog {
                previous_signature,
                offline,
            } => {
                self.registry.expires = 0;
                self.registry
                    .refresh(payload, aux, previous_signature.as_deref(), now, offline)
                    .map(|(reply, _)| reply)
            }
            Command::Rotate {
                previous_signature,
                previous_bytes,
            } => {
                self.registry.expires = 0;
                self.registry.rotate(
                    payload,
                    aux,
                    previous_bytes,
                    previous_signature.as_deref(),
                    now,
                )
            }
            Command::Transfer {
                pin,
                roots,
                preflight,
            } => {
                let profile = self.profile.as_ref().ok_or("missing data policy")?;
                let catalog = self.registry.current(now)?.ok_or("missing catalog")?;
                let staged = delivery::Import::open(catalog, profile, payload, &pin, &roots, aux)?;
                if preflight {
                    staged.preflight(&[], None)
                } else {
                    staged.finish(&staged.source.document, &[], None)
                }
            }
            Command::ReadData { pin, document } => {
                let profile = self.profile.as_ref().ok_or("missing data policy")?;
                let catalog = self.registry.current(now)?.ok_or("missing catalog")?;
                if document {
                    let (_, body) = profile.document(catalog, payload, pin.as_deref())?;
                    Ok(Reply::Save(body.to_vec()))
                } else {
                    let result = profile.open(catalog, payload, pin.as_deref())?;
                    encoded(Values {
                        receipt: result.receipt,
                        items: result.items,
                    })
                }
            }
        }
    }
}
