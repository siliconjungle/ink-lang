# Signed data packs

Use a data pack to distribute records such as palettes, presets, probabilities
or a finite collection of linked templates. The receiving application owns
the definitions, limits and interpretation of those records. A pack can
supply values and links. It cannot introduce an Ink program, declare a
schema, select a migration or request a host capability.

For a new generation algorithm or behavior, use a separately authorized
[metered source package](sandbox.md) where a platform permits it. A trusted
host can run that algorithm ahead of time and publish the resulting values
through this profile. Never interpret a text field as code, a filename, a
URL, a shader, an action or a grant. A valid record still needs application
checks such as ranges, known assets, finite floats and valid graph topology.

## Try it locally

Run from a distribution checkout with `ink` on the path. The example uses
disposable signing keys. Keep the application interface, policy, trust root
and checkpoint store under the host's control.

```sh
work=$(mktemp -d)
policy=examples/data/counter-policy.json
ink package api examples/packages/counter -o "$work/host.inki"
ink registry pack-data "$work/host.inki" "$policy" 1.0.0 examples/data/readings.json -o "$work/counts.inkdata"
ink registry keygen "$work/operator"
author=$(ink registry keygen "$work/author")
ink registry init "$work/public" --id example.data --root "$work/operator" -o "$work/trust"
ink registry grant "$work/public" sample.readings "$author" --root "$work/operator"
ink registry sign "$work/counts.inkdata" --key "$work/author" -o "$work/signature"
ink registry publish "$work/public" "$work/counts.inkdata" --signature "$work/signature" --root "$work/operator"

ink registry fetch sample.readings '=1.0.0' --source "$work/public" --trust "$work/trust" \
  --cache "$work/cache" -o "$work/delivered"
ink registry load-data "$work/host.inki" "$policy" "$work/delivered" \
  --trust "$work/trust" --cache "$work/cache" --offline -o "$work/readings.inkport"
```

The output has two readings, 34 and 55, and one link from `first` to
`second`. A successful `load-data` prints the admitted values and signed
release receipt. With `-o` it also writes a new portable document. An
existing output is never overwritten. Use `--sha256` with a digest from a
trusted lock or replay manifest to require one exact release.

Use the same [catalog, mirroring, freshness, revocation and key rotation
commands](package-registry.md) for either kind of package. The CLI
`fetch` and `verify` commands check the transport envelope. Neither implies
that the body passes a particular destination's rules. Source-only paths,
including `vendor` and sandbox admission, reject data packs.

## Trusted configuration

The [example policy](../examples/data/counter-policy.json) authorizes only
`ink:sample.counter/v1/Count`, schema 1, with the role `component`.
Even though the host interface also contains an event, a mutable resource
and functions, the pack cannot activate any of them. The schema version and
record role contribute to the typed wire layout. Unknown schemas fail
admission here. [Portable saves](portable-data.md) have a separate option
to retain unavailable records as opaque bytes.

| Limit | Maximum in the reader |
| --- | ---: |
| Pack bytes | 32 MiB native, 16 MiB web, also capped by trust and policy |
| Records | 65,536 total plus a required limit per allowed type and schema |
| Links | 262,144 total and 256 from a single record |
| Values | 250,000 decoded JSON nodes in aggregate, also subject to the portable decoder |
| Type rules | 1,024 |
| Trusted interface and policy | 8 MiB and 1 MiB |
| Web response | 24 MiB |

Pass one `.inki` or a JSON array of interfaces including all imports.
The reader checks their identities and import digests. These consistency
checks cannot authenticate a host policy obtained from an author. A native
host can instead register its own definitions in a `portable::Catalog`.

The host decides whether links may form cycles. Use a visited set and a
work limit when traversing. Check that required records exist and that the
application can afford any expansion requested by valid values. A 32-bit
count, for example, may exceed a sensible allocation. Validate the full
candidate, then merge with `Document::combine` or stage one transaction.
A rejected set must leave the previous state intact. Retain provenance
separately when a later launch must recheck authorization.

For a native save, use a [signed selection](portable-data.md#transfer-signed-records)
to install a closed subset or convert its records with a separately pinned
package. The destination can veto the full candidate before publication.

## Native Rust

```rust
use verified_language::{
    package_registry::{Client, data::Profile},
    portable::Document,
    LangResult,
};

// The host provisions the profile, clock, client and current state.
fn stage(
    client: &Client<'_>, profile: &Profile, bytes: &[u8], pin: &str,
    current: &Document, clock: impl Fn() -> u64,
) -> LangResult<Document> {
    let pack = client.load_data(profile, bytes, Some(pin))?;
    for item in &pack.items {
        let n = item.value["value"].as_u64().ok_or("missing reading")?;
        if n > 100 { return Err("reading out of range".into()); }
    }
    let candidate = current.combine(&pack.document)?;
    client.ensure_fresh(clock())?;
    Ok(candidate)
}
```

Use `Profile::from_interface(policy_bytes, api_bytes)` once for the trusted
configuration. For an embedded host with its own verified checkpoint,
`Profile::open` returns decoded records. `Profile::document` validates every
record and borrows the exact document bytes from the signed pack. Neither
method advances a checkpoint. Recheck the clock and the current signed head
at the point of admission. Persist a newer valid head even when a pack is
revoked. Hosts decide how to retire previously activated content.

## Browser and Node reader

The reader also offers [linked transfer review](web-sandbox.md#review-a-signed-transfer).
After refreshing, use `reader.preflightTransfer(pack, request)` and
`reader.transfer(pack, request, approve)` directly. There is no converter
setup or execution in the data-only profile.

```sh
python3 tools/build_web_sandbox.py --data-only build/ink-data
node tools/verify_data_reader.mjs target/release/ink build/ink-data
node tools/verify_data_reader.mjs target/release/ink build/ink-data --browser chromium
```

Use a fresh directory. Firefox and WebKit can replace Chromium in the last
command. The [same worker deployment requirements](web-sandbox.md#build)
apply. Pin the whole reader directory. The trusted module has no imports,
a 256 MiB linear memory ceiling and no embedded compiler guest. The worker
recognizes only configuration, catalog refresh, planned rotation and typed
data reads. It has no unsigned mode. The host controls the number of
workers and the surrounding JavaScript memory.

```js
import {createDataReader, indexedDBCheckpoints} from './ink-data/data.mjs';

const store = indexedDBCheckpoints('example-data');
const reader = await createDataReader({trust, store, api, policy});
try {
  await reader.refresh(signedCatalogBytes);
  const {receipt, items} = await reader.read(packBytes, expectedSha256);
  // Check application invariants before use. For a portable binary instead,
  // call reader.document(packBytes, expectedSha256).
} finally {
  await reader.close();
  await store.close();
}
```

`trust` is a local object. Supply `api`, `policy`, catalog and pack as byte
arrays. An argument-free `refresh()` requests offline reuse within the
host's offline window. Use durable checkpoints for installed content.
Serialize commits across hosts that share a store. Readers check for a
changed head before and after reading. These checks do not protect an
application whose own code or trusted storage has been replaced.

## Format and measurements

The pack starts with the eight bytes `INKDATA1`, a little-endian 32-bit
header length, up to 4,096 bytes of compact UTF-8 JSON in the field order
`name, version`, then exactly one canonical revision-zero `INKPORT1`
document. Record keys and link lists are sorted and unique. All links resolve
inside the same document. The pack must contain at least one record.
[Release format 2](package-registry.md#wire-format-and-interoperability)
uses a separate signature domain and has no dependencies. The existing
object storage suffix is independent of format.

The reader fixture uses a signed 847,980-byte pack of 4,096 linked records
including a cycle. It checks every value and link, verifies the exported
bytes against native Rust and tests an altered digest, cross-format input,
revocation, offline restrictions and rollback. The full source worker and
the standalone reader measured 10,600,463 and 853,248 uncompressed Wasm
bytes respectively on the same Apple M4 Pro build with Rust 1.90, opt-level
2, 16 codegen units and LTO disabled.

| Engine | Rebuild the admitted document | Return validated bytes |
| --- | ---: | ---: |
| Node 22 | 9.58 ms | 7.13 ms |
| Chrome 159 | 10.0 ms | 7.7 ms |
| Firefox 157 | 10 ms | 7 ms |
| WebKit 27.2 | 12 ms | 10 ms |

These are medians of three alternating pairs of runs, each with three
warmups and eleven measurements. They cover the warm worker round trip
and checkpoint checks, excluding initial catalog verification, fetch and
application-specific processing. Each result had SHA-256
`ddb39dd53e369dd359bc87cc2a0a1c8aaaba43faa1bff30931dd74336764eefe`.
Browser timer resolution affects these figures. This test cannot qualify
a console or replace independent security review.
