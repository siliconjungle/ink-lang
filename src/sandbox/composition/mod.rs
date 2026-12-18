//! Host-selected compositions of independently checked packages. The compiler
//! can reason about all edges. Each package keeps its own Wasmi instance,
//! caps, local state and outbox. Only named values cross declared edges.
use super::{protocol::Boundary, *};
use ink_core::core::Type;
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Input(String),
    From(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stage {
    pub id: String,
    pub entry: String,
    pub arguments: Vec<Source>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub format: u32,
    pub stages: Vec<Stage>,
    pub outputs: Vec<String>,
    /// Optional expectation from a separately compiled public interface graph.
    /// Runtime admission always derives it again from the actual archives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interface_sha256: Option<String>,
}

/// Trusted host configuration. A project can load these bytes from any
/// transport. Verify any required publisher and freshness policy first.
pub struct Member<'a> {
    pub archive: &'a [u8],
    pub policy: Policy,
}

/// Reservation across all members. One round permits at most one fresh
/// compilation, one checkpoint validation and one invocation per member.
/// Linear memory is not a process RSS limit.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Budget {
    pub stages: u32,
    pub archive_bytes: u64,
    pub memory_bytes: u64,
    pub compile_fuel: u64,
    pub call_fuel: u64,
    pub compile_allocation: u64,
    pub call_allocation: u64,
    pub transfer_bytes: u64,
    pub events: u64,
}
impl Default for Budget {
    fn default() -> Self {
        Self {
            stages: 8,
            archive_bytes: 32 << 20,
            memory_bytes: 256 << 20,
            compile_fuel: 4_000_000_000,
            call_fuel: 480_000_000,
            compile_allocation: 768 << 20,
            call_allocation: 256 << 20,
            transfer_bytes: 32 << 20,
            events: 256,
        }
    }
}

/// Nominal types carry the public API digest of each referenced owner.
/// A matching string spelling alone cannot unify two different schemas.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Port {
    pub ty: Type,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub owners: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CheckedStage {
    pub package_sha256: String,
    pub program_sha256: String,
    pub policy_sha256: String,
    #[serde(flatten)]
    pub interface: StageInterface,
}
impl std::ops::Deref for CheckedStage {
    type Target = StageInterface;
    fn deref(&self) -> &Self::Target {
        &self.interface
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct StageInterface {
    pub package: String,
    pub api_sha256: String,
    pub entry: String,
    pub kind: String,
    pub requires: Rights,
    pub arguments: Vec<Source>,
    pub params: Vec<(String, Port)>,
    pub result: Port,
}

#[derive(Clone, Default, Debug, Serialize)]
pub struct Access {
    pub readers: BTreeSet<String>,
    pub writers: BTreeSet<String>,
    pub emitters: BTreeSet<String>,
}

/// Inspection data only. There is no constructor from a serialized report.
#[derive(Clone, Debug, Serialize)]
pub struct Description {
    pub format: u32,
    pub plan_sha256: String,
    pub interface_sha256: String,
    pub guest_sha256: String,
    pub order: Vec<String>,
    pub stages: BTreeMap<String, CheckedStage>,
    pub inputs: BTreeMap<String, Port>,
    pub outputs: BTreeSet<String>,
    pub reservation: Budget,
    pub effects: BTreeMap<String, Access>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    pub format: u32,
    pub plan_sha256: String,
    #[serde(deserialize_with = "crate::packages::unique")]
    pub members: BTreeMap<String, Save>,
}

pub struct Composition {
    description: Description,
    members: BTreeMap<String, Session>,
    ticket: u64,
    pending: Option<BTreeMap<String, PendingCall>>,
}
mod apply;
mod link;
mod preflight;
pub use apply::{Delivery, Receipt, Review};
pub use preflight::Preflight;
