# Portable application data

[Runtime checkpoints](portable-snapshot.md) retain exact executable identities.
The portable module stores independent values that can survive a compiler
change or move between hosts. Public IDs come from the [package interface](packages.md).
An application chooses which types and versions to admit. A data file cannot
install a package, choose a migration path or grant a capability.

## Flow

1. Build a portable::Catalog from the checked interfaces for each supported
   release. The catalog maps a public type ID and a positive schema version to
   a structural descriptor. A role or shape change under the same identity and
   version fails. Include older definitions while an upgrade is supported.
2. A Definition encodes one value with the existing checked snapshot codec.
   The identity binds the public ID, schema version, shape and role. A
   Document contains entries keyed by stable object ID, explicit links and
   independent payload bytes. Its sorted encoding covers the complete document
   with SHA-256. A checksum detects damage. Authenticate saves separately.
3. Use Document::select to copy named roots and their transitive links. Cycles
   are allowed. Document::combine rejects ID collisions. Only data travels.
   Decide whether a transferred object is permissible before combining it.
4. Use Catalog::preflight with an Admission naming the destination versions,
   required types, preservation policy and total migration budget. Each entry
   is ready, preserved opaque, upgraded by a known path or blocked. Unknown
   optional bytes can round-trip untouched. Required missing types, inconsistent
   known data and downgrades fail. A destination can reject all unknown data.
5. Register edges from version N to N+1. Migration::AddFields preserves existing
   field types and fills missing Option fields with None. Supply typed defaults
   through Definition::with_default for other additions. Renames and conversions
   require an explicit function. Migration::Ink uses an approved pure package
   entry under sandbox budgets. Every output is checked against its target
   schema. The original document stays untouched on any failure.
6. Store::upgrade publishes the complete validated document with a checked
   previous revision, advisory writer lock, revision conflict check and
   same-directory replacement. Store::open reports recovery from a damaged
   current file. A manual rollback writes a new revision. A missing or invalid
   pair of existing saves does not silently create a blank document. Use a
   dedicated trusted directory and retain external backups. Directory sync is
   performed on Unix. Filesystem atomicity and power-loss behavior depend on the
   platform and volume.

The Rust API is exercised end to end in [tests/portable.rs](../tests/portable.rs).
The [migration example](../examples/packages/migrate/migration.ink) maps an
old record to a renamed field and an explicit default in ordinary Ink.
Use immutable application payloads. Export a value record for a table or
a mutable collection. This layer does not copy process handles, pending
external operations or authorization state. Its wire limits are 8 MiB per
value, 64 MiB per document, 65,536 entries and 256 explicit links per entry.
