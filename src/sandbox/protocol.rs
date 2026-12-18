//! The compiler guest receives bytes only. No host imports or callback handles.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Rights {
    #[serde(default)]
    pub reads: BTreeSet<String>,
    #[serde(default)]
    pub writes: BTreeSet<String>,
    #[serde(default)]
    pub emits: BTreeSet<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub kind: String,
    pub requires: Rights,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub format: u32,
    pub name: String,
    pub package_sha256: String,
    pub program_sha256: String,
    pub entries: BTreeMap<String, Entry>,
}

// The ordinary report wire stays stable. Only the host building a composition
// asks the checked compiler for signatures. No .inki file enters this path.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Signature {
    pub params: Vec<(String, ink_core::core::Type)>,
    pub result: ink_core::core::Type,
}
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Boundary {
    pub apis: BTreeMap<String, String>,
    pub calls: BTreeMap<String, Signature>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub entry: String,
    pub arguments: Value,
    pub state_limit: u32,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub commit: u64,
    pub position: u64,
    pub channel: String,
    pub value: Value,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    pub result: Value,
    pub committed: bool,
    pub version: u64,
    pub events: Vec<Event>,
    pub checkpoint: Vec<u8>,
}
