# Signed packages on storage you choose

Any directory, static site, store integration or object service can distribute
the same bytes. Ink has no default registry URL, discovery service, publishing
account or global key store. The signed statements contain no hosting address.
Mirrors can change independently of package identity and publisher signatures.

An author signs the exact archive and its package identities. A catalog operator
authorizes each package name and signs the list of releases and revocations.
Recipients choose the trust anchor, source, cache, freshness limits and local
policy. A valid signature confers **no execution permission**. Pass downloaded
code through the [metered sandbox](sandbox.md), including compilation.
For [data-only packs](data-packs.md), the recipient checks every record against
its own trusted schemas. `registry verify` and `fetch` check provenance for
either format. Use `registry load-data` to check content against those schemas.

## End-to-end example

Run from a distribution checkout with a built `ink` on the path. Use a fresh
working directory for the keys and cache. Only the two public files in the
example's mirror need to be served. Never expose the key or cache directories.
The example generates disposable keys solely to demonstrate both roles.
Its recipient requires a [restricted desktop worker](desktop-sandbox.md#require-a-worker-from-the-cli).
For an end-to-end script that also links packages and restores a save, try
[two authors, one save](../examples/composition/README.md).

```sh
work=$(mktemp -d)
ink package pack examples/packages/counter -o "$work/counter.inkpkg"

# Operator
ink registry keygen "$work/operator.key"
ink registry init "$work/origin" --id sample.community --root "$work/operator.key" -o "$work/trust.json"

# Author
author=$(ink registry keygen "$work/author.key")
ink registry sign "$work/counter.inkpkg" --key "$work/author.key" -o "$work/release.json"

# Operator, after independently checking the author's public key
ink registry grant "$work/origin" sample.counter "$author" --root "$work/operator.key"
authority=$(ink registry public "$work/operator.key")
ink registry review "$work/origin" "$work/counter.inkpkg" --signature "$work/release.json" --authority "$authority" > "$work/review.json"
cat "$work/review.json"
# Check registry, publisher and package against your out-of-band records first.
head_sha=$(python3 -c 'import json,sys; print(json.load(sys.stdin)["head_sha256"])' < "$work/review.json")
ink registry publish "$work/origin" "$work/counter.inkpkg" --signature "$work/release.json" --root "$work/operator.key" --if-head "$head_sha"
ink registry mirror "$work/mirror" --source "$work/origin" --trust "$work/trust.json" --cache "$work/operator-cache"

# Recipient with a separately provisioned trust.json
ink sandbox doctor
ink registry list counter --source "$work/mirror" --trust "$work/trust.json" --cache "$work/cache"
ink registry fetch sample.counter '=1.0.0' -o "$work/download.inkpkg" --source "$work/mirror" --trust "$work/trust.json" --cache "$work/cache"
ink sandbox inspect "$work/download.inkpkg" --isolated --source "$work/mirror" --trust "$work/trust.json" --cache "$work/cache"
ink sandbox run "$work/download.inkpkg" examples/packages/counter/host-policy.json examples/packages/counter/calls.json \
  --state "$work/state" --isolated --source "$work/mirror" --trust "$work/trust.json" --cache "$work/cache"

# Explicit, time-limited offline use
ink registry verify "$work/download.inkpkg" --trust "$work/trust.json" --cache "$work/cache" --offline
```

An offline reviewer can use a pinned authority public key with `review` and
no private key. This checks the archive, signature, grant, dependencies,
revocations, version and proposed catalog limits without signing, storing an
object or advancing a checkpoint. The result describes a candidate. It grants
no execution or installation rights. Keep the exact reviewed archive and
attestation, compare them with the approved release, and pass the returned
`head_sha256` to `publish --if-head`. This binds the update to that catalog
revision. Publication rechecks the proposal and rejects a concurrent change.

Choose `--source` per invocation. For an existing static endpoint pass its
base HTTPS URL. For development, a numeric loopback HTTP URL without credentials
is also accepted. For example, serve just the mirror directory with
`python3 -m http.server 8877 --bind 127.0.0.1 --directory "$work/mirror"` and
set `--source http://127.0.0.1:8877`. Use the same cache across mirrors to
keep rollback protection. The CLI never silently retries in offline mode.

The host verifies the signed input at admission and again before publishing
a sandbox command's result. A withdrawal, expiration or change of catalog
during the command cancels publication. The same applies if a required
refresh fails. Keep the host's trust and cache directory separate from saves
and recordings. The [loopback check](../tools/check_package_registry.py)
can serve a signed revocation between the two reads. Run
`python3 tools/check_package_registry.py PATH_TO_INK --isolated` with Node
and a bundled build that includes HTTP support to exercise both modes.

`fetch` selects the highest eligible version matching a semver range. Pin
`--sha256` for reproducible downloads. A revoked exact pin fails. The
transport digest is SHA-256 of the precise archive **bytes**. Keep the
sandbox's independent `package_sha256` policy pin from the inspected
canonical package. Reformatting JSON can change the former while leaving the
latter unchanged.

In Rust, `verify_package(bytes, package_sha256)` checks both identities.
Its receipt refers to the signed file. For exact release selection, use
`fetch` with the original byte digest. Always recheck permission before
publication, including on a retained worker.

For authoring with a reviewed dependency, use `ink registry vendor` with the
same arguments as `fetch` and `-o FRESH_DIRECTORY`. It writes the locked
closure into the [local resolver layout](packages.md) with a copy of the
original archive and a receipt. It runs no compiler or installation hooks.
Use `ink package lock WORKSPACE --registry FRESH_DIRECTORY` for trusted local
development. The digest on the downloaded archive does not certify later
edits to extracted files.

## Revocation and renewal

```sh
ink registry revoke "$work/origin" publisher "$author" --root "$work/operator.key"
ink registry mirror "$work/mirror" --source "$work/origin" --trust "$work/trust.json" --cache "$work/operator-cache"
# Expected to fail before sandbox initialization
ink sandbox inspect "$work/download.inkpkg" --isolated --source "$work/mirror" --trust "$work/trust.json" --cache "$work/cache"
```

To withdraw one release, use `revoke DIR archive SHA256 --root KEY` with the
archive digest. To rotate an author key, grant the replacement for the
package, publish a new version and revoke the old key. Revocation is
append-only and affects dependents transitively. A recipient who has learned
a newer revocation rejects the previous catalog across all mirrors and the
offline cache. Store and protect that checkpoint alongside the trust anchor.

An offline client cannot see a new revocation before refresh. Each admission
requires a current catalog according to both the operator expiry and the
recipient's maximum age. Catalogs expire after one day by default. Choose
`--ttl SECONDS` at initialization or any operator edit. Refresh explicitly
with `ink registry renew DIR --root KEY` and replicate the new catalog.
A shorter client setting always wins. Long-running hosts must refresh
regularly, recheck at each load and use their own policy for terminating
already-running sessions. Withdrawal leaves existing saved data intact.

### Deliver an offline update

Carry `catalog.json` by any means and run
`ink registry refresh CATALOG --trust TRUST --cache CACHE`. This advances the
signed checkpoint without fetching or executing any package. Previously
connected clients see a changed checkpoint on their next admission check.
Keep one writable, host-owned cache per trust domain. The native cache and
the supplied web stores remember the last successful observation time.
Clock rollback below this time blocks new admissions. Protect the clock
and the checkpoint against rollback independently of the content cache.

`max_offline_age_seconds` is an optional local policy. It can shorten the
ordinary maximum age for reuse of saved bytes. Zero disables that reuse.
Use `Client::connect(None, ...)`, `Worker::refresh_offline` or the web
worker's `refresh()` for cached data. When supplying bytes explicitly, a
host takes responsibility for choosing a fresh delivery path. A signed
catalog by itself cannot prove live connectivity. No disconnected recipient
can learn a withdrawal that has not reached it.

### Replace an authority during normal operation

Prepare the next protected signing key separately. For example, choose
fresh output names and run these commands on the operator machine and
then on each recipient.

```sh
# Operator
ink registry keygen next.key
ink registry rotate REGISTRY --root current.key --new-root next.key -o change.json
# Recipient
ink registry adopt change.json --trust trust.json --cache CACHE -o next-trust.json
ink registry list --trust next-trust.json --cache CACHE --offline
```

Publish the change file alongside the new catalog using your choice of
transport. Neither key is part of this file. `rotate` writes the transition
before replacing the directory head under the publisher lock. Use a
protected output directory outside the served tree until both writes
succeed. Ordinary mirrors continue to copy signed content only. Provision
each transition explicitly on mirrors that also verify their own updates.

The next key signs a catalog with exactly one sequence increment and the
same registry, grants, releases and revocations. The previous authority
signs the two key identities, sequence, registry and both catalog signatures
in a separate domain. A recipient reconstructs the predecessor and verifies
all three signatures. The original cache scope stays fixed, so both cached
objects and rollback history survive. A policy remembers up to 128 retired
keys and rejects their reuse. Preserve every local permission and limit.
Use the returned replacement trust for all future connections. Retire old
sessions and reauthorize saved state against the new catalog.

If delivery was delayed, supply `--head PATH` to `adopt` with a fresh,
history-preserving catalog signed by the successor. Each change must be
verified in order. The final signed head must meet the local age and expiry
checks. The new checkpoint is persisted before writing replacement trust.
If interrupted, repeat adoption with the old trust and the same change and
head into a fresh output file. This procedure assumes the existing authority
is trustworthy. A compromised key requires independent recovery.

## Transport contract

| Relative object | Purpose |
| --- | --- |
| `catalog.json` | Current signed catalog. Publish last. |
| `objects/<64 lowercase hex digits>.inkpkg` | Immutable bytes addressed by SHA-256. |

Static serving needs GET only. Mirror copying selects live signed objects
and the signed head explicitly. Work files, signing keys, hidden lock files and
unreferenced content never enter the transfer list. Previously published
objects can remain in storage after revocation. Readers enforce eligibility
even with a cached byte-for-byte copy. A mirror operation that skips a
revoked object does not require deletion rights.

For destinations implementing HTTP PUT, `registry mirror DESTINATION` creates
objects with `If-None-Match: *`, reads back their contents, and changes the
catalog using a strong ETag and `If-Match`. The server must enforce conditional
writes. A conflict stops publication. Servers without the write contract can
use their own uploader to move the same directory layout, publishing the head
last. Redirects, credentials in URLs, implicit proxies and compressed or
partial responses are disabled. For an HTTPS source, `--token-env NAME`
reads a bearer credential from the named variable. For a write destination
use `--to-token-env NAME` separately. The CLI never supplies one to another
origin. Hosts needing custom credentials or routing can implement
`package_registry::Source` and `Target`.

The `registry-http` feature is enabled by default. Build with
`--no-default-features` for a directory-only CLI; add `--features fast-heap`
to keep the faster allocator for ordinary commands. The pure verifier also builds
for `wasm32-unknown-unknown`. Browsers and platform hosts can supply bytes,
a trusted clock and durable storage to `SignedCatalog::verify`. Commit its
new checkpoint before handing an admitted object to a sandbox. Use a fresh
verification after a policy change. Use `Client::verify_archive` or
`Client::fetch` for native admission. The `VerifiedCatalog` value itself is
a point-in-time snapshot.

## Trust and limits

Provision `trust.json` through an authenticated path independent of the
download endpoint. Verify the registry scope, authority key and minimum
sequence before the first connection. `ink registry public KEY` prints the
public key. CLI key files are unencrypted secrets, created exclusively with
owner-only permissions on Unix. Back them up securely and keep them outside
any served directory. Use the Rust `Signer` interface to integrate an offline
device or a different secret manager.

- An empty local `allow` uses the catalog's exact grants. To further restrict
  releases, supply a list of objects with `package` and `publisher` fields.
  Every dependency must also satisfy this list. `blocked_publishers` and
  `blocked_archives` take precedence.
- `min_sequence` bounds the first trusted revision. Clients reject rollback,
  same-revision conflicts, future issuance, rewritten history and stale heads.
  A new local cache cannot know what was observed by another machine.
- `max_age_seconds` and `max_archive_bytes` are local limits. The archive
  default is 8 MiB and the protocol ceiling is 32 MiB. Catalogs have an 8 MiB
  ceiling, with at most 8,192 releases. A structural JSON budget bounds large
  arrays of small values. Sandbox compilation has separate limits.
- `signature_workers` defaults to one and accepts up to 16 on desktop.
  Parallel verification always checks the same signatures in bounded groups.
  The portable Wasm verifier uses a single worker.
- Corruption, policy denial, failed reads or signature errors stop admission.
  There is no fallback to unsigned local use during a verified invocation.
  Put the access arguments after the ordinary `sandbox` options.
  Keep a host-owned cache directory and a reliable clock.

The protocol borrows signed metadata, freshness and rollback checks from
[The Update Framework](https://theupdateframework.github.io/specification/latest/).
It starts with a single out-of-band authority key and supports planned
dual-signature changes. There is no threshold root policy,
transparency log, global fork detection or recovery from authority compromise.
It does not implement the complete TUF specification. To replace a compromised
authority, distribute a new pinned policy and a vetted minimum revision over
an independent trusted channel. Authenticate operators before issuing grants.
Publisher identity here means control of an authorized signing key. It says
nothing about the person's legal identity, behavior or safety. Public systems
still need moderation, aggregate resource limits and independent security review.

## Wire format and interoperability

Version 1 uses [Ed25519](https://www.rfc-editor.org/rfc/rfc8032.html) and
[dalek strict verification](https://docs.rs/ed25519-dalek/latest/ed25519_dalek/struct.VerifyingKey.html#method.verify_strict).
Keys, signatures and digests are lowercase hex. The signing message is the
ASCII domain, a zero byte and compact UTF-8 JSON for the typed body in the
following field order. All fields are required. Strings in signed bodies are
bounded ASCII tokens with no escaping. Timestamps are integer UTC seconds.
Sequence and time fields fit in exactly represented JavaScript integers.
Versions are strings. Arrays retain order.

| Domain or structure | Fields in order |
| --- | --- |
| `ink.release.v1` | `format, publisher, package, sha256, bytes, dependencies` |
| `ink.data.release.v1` | `format, publisher, package, sha256, bytes, dependencies` |
| Package or dependency binding | `name, version, unit_sha256` |
| Release attestation | `release, signature` |
| `ink.catalog.v1` | `format, registry, authority, sequence, issued, expires, grants, releases, revoked_publishers, revoked_archives` |
| Grant | `package, publisher` |
| Catalog envelope | `catalog, signature` |

A format-2 data release uses the second domain. It has an empty dependency
list and the SHA-256 of the complete pack for both hashes. All versions of
a name keep the same format within a catalog. An older verifier that only
understands source packages rejects mixed catalogs. Use separate catalogs
while older clients still need source updates.

Each format-1 source release binds every transitive unit digest from the package lock in
ascending name order. Publish dependencies first. The same signed release
can enter a second independently operated catalog if that operator authorizes
the key and all dependencies. No URL is signed. The catalog scope is signed.
The test harness verifies Rust signatures independently with Node and the
benchmark sends independently signed Node catalogs through the Rust verifier.

```sh
cargo test --locked --test package_registry
python3 tools/check_package_registry.py target/debug/ink
INK_SIGNATURE_WORKERS=1,4 node tools/bench_package_registry.mjs target/release/ink target/release/ink
```

### Measured verification cost

A local release build on an Apple M4 Pro verified an unchanged catalog
and one pinned package in a fresh CLI process. Node signed each release and
the catalog independently, and each trial checked the returned package,
digest and revision. Trials alternated the binaries and worker counts.
Each value below is the median elapsed time for 25 measured processes.

| Releases | One signature worker | Four signature workers |
| ---: | ---: | ---: |
| 1 | 4.37 ms | 4.37 ms |
| 32 | 5.51 ms | 4.97 ms |
| 512 | 20.61 ms | 10.90 ms |
| 2,048 | 69.09 ms | 29.07 ms |

The last catalog occupied 1,004,964 bytes. These timings include process
startup and local file I/O. They exclude network delay, compilation and guest
invocation. Use verification on admission, with explicit refresh boundaries,
outside a frame loop. The worker choice has no effect on package privileges.
