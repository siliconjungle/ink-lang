# Reproducible generation

Use ordinary Ink modules for your algorithm. Put boundaries, resource grants and
persistent collections in the host. A community author can supply the entire
selection algorithm as an ordinary package with a single pure export.

Try [Mosaic](../examples/regions/mosaic/README.md) to edit these generators
in a browser, keep authored cells fixed and move a bounded window. Its
export includes the source, packages, plan and checkpoint for the CLI.

## Generate a region from the command line

Run the [standalone walkthrough](../examples/regions/README.md) to exercise
isolation, pause, editing, algorithm upgrades and moving windows together.
The following steps show the individual host commands.

The [start plan](../examples/regions/start.json) requests twelve cells on
layer 2. The [fill package](../examples/packages/fill/lib.ink) supplies seeded
values on layer 1. The [mosaic package](../examples/packages/mosaic/lib.ink)
scores four colors and rejects any forbidden value. A preferred value earns three points. Each matching neighbor earns
two. Two matching neighbors can outweigh a preference. A hard exclusion
always wins over a score. Authored rows on layer 0 bypass both algorithms.
Change the packages to change these rules. The host only knows about cells,
ordered inputs, and rows of words.

Use a compiler with the bundled sandbox. For a local authoring exercise,
start from the repository root and choose a fresh directory.

~~~sh
out=$(mktemp -d)
ink package pack examples/packages/fill -o "$out/fill.inkpkg"
ink package pack examples/packages/mosaic -o "$out/mosaic.inkpkg"

generate_region() {
  plan=$1
  shift
  ink sandbox generate "$plan" \
    --bind 1 "$out/fill.inkpkg" examples/packages/fill/host-policy.json \
    --bind 2 "$out/mosaic.inkpkg" examples/packages/mosaic/host-policy.json \
    "$@"
}

generate_region examples/regions/start.json --workers 2 --budget 21 \
  --save "$out/pause.field" > "$out/paused.json"
pause=$(python3 -c 'import json,sys; print(json.load(sys.stdin)["checkpoint_sha256"])' < "$out/paused.json")
generate_region examples/regions/start.json --resume "$out/pause.field" "$pause" \
  --save "$out/first.field" > "$out/first.json"
first=$(python3 -c 'import json,sys; print(json.load(sys.stdin)["checkpoint_sha256"])' < "$out/first.json")
generate_region examples/regions/edit.json --resume "$out/first.field" "$first" \
  --save "$out/edited.field"
~~~

The first run pauses with `output: null`. Its 21 evaluations include 19
cells on layer 1, covering the extra neighbors read by layer 2. The second
finishes with 31 evaluations in total. The last call writes 88 at (1, 0, 0)
and reevaluates just four cells. Two change. The neighboring authored 77
survives. Repeating the same edit evaluates zero cells.

- `format` is 1. The seed and layer identifiers are unsigned 32-bit values.
  Source layers are writable. Each generated stage declares a layer, a pure
  export and an ordered list of earlier layers with signed 3D offsets.
- Each `writes` entry replaces one source cell. Empty rows erase that cell.
  A row is a key plus an array of unsigned 32-bit words. Duplicate cells
  and duplicate keys within a cell are rejected. An algorithm never selects a destination or a path.
- `demand` replaces the whole active window set. Coordinates are signed
  32-bit values and both ends are inclusive. Omit the field to keep the
  current windows on an edit. An empty array unloads them. Move windows to
  explore an unbounded sequence of bounded requests. Generated rows that
  leave the windows and their dependencies are evicted. Manage retained
  authored input separately. `invalidate` explicitly queues a region.
- A complete report includes every retained generated row, including the
  upstream halo. Filter by layer and requested window for display. The
  stable identity is `(layer, cell, key)`. Apply `changed` rows and
  `removed` identities atomically. A pending report contains neither.
- `--budget` counts cell evaluations for this invocation. Reported work
  accumulates across a paused job. Finish a paused request using the same
  parsed plan. After commit, writes, invalidations and windows may change.
  A changed seed, source list, graph, algorithm, or compiler guest needs
  a fresh field. Concurrency may change across resumes.

### Upgrading the compiler or a generation algorithm

Save the authored inputs separately from the field cache. Include the seed,
current source rows, overrides, rule versions and the requested windows.
If edits are deltas, keep the original inputs plus the ordered deltas or
materialize their current values. A lone final edit cannot reconstruct the
whole field.

For example, start a field with `start.json`, pause after 21 visits, finish
the job and apply `edit.json`. An upgrade that changes the compiler guest
changes the generation graph identity even when the same package archives
can still be loaded. The host can rebuild without modifying the original.

1. Keep the last trusted checkpoint, digest and authored inputs. Discard
   any provisional output from an unfinished request.
2. Recheck the packages and host grants. Generate into a **new** slot from
   the full authored input, omitting `--resume`. Resume pauses with the new
   slot and matching digest. Replay any retained edits in order.
3. Validate the complete output by `(layer, cell, key)` and compare the
   values that should survive the upgrade. Save the new receipt before
   switching the active slot. On failure keep the previous slot.

Keep the old compiler if a recorded execution must be replayed exactly.
See [sandbox upgrades](sandbox.md#what-to-keep-across-a-compiler-upgrade)
and the [working example](../examples/regions/README.md).

### Authority and limits

Only the host selects archive files, policies, trust and worker counts.
For community code use `--isolated` on a supported desktop together with
`--trust FILE --cache DIR` and either `--source DIR_OR_URL` or `--offline`.
The host checks every layer against the signed catalog before compilation
and again before publication. Policies still have to pin each archive and
grant its pure entry. Each restricted process receives pinned bytes and
a policy. No registry credentials cross that boundary. See
[desktop sandboxing](desktop-sandbox.md) and [distribution](package-registry.md).

Keep the returned checkpoint digest in a **separately trusted record**.
The example reads it from a fresh receipt in a private directory. A digest
supplied by a downloader alongside arbitrary save bytes provides no
authentication. A checkpoint can contain authored inputs and provisional
work. Protect it like the original data. `--save` publishes only to a new
name in an existing directory on a filesystem supporting hard links.
Keep the previous checkpoint and trusted receipt until both new outputs
have been persisted. Drop a paused checkpoint to abandon that request.

The CLI accepts at most eight instances across all layers, 32 MiB of
archives and 512 MiB in aggregate guest linear memory. The separate OS
worker limits include the host interpreter. Both front ends bound the
field to 16,384 generated cells including dependencies, 16,384 authored
cells, eight rows and 64 words per cell, and 32 reads per stage. These
are host ceilings. A stricter policy can still reject a call or a reply.

### Continue from a browser or Node

Pass byte arrays and host policies to a [sandbox worker](web-sandbox.md).
Here `start` and `edit` are the two JSON plans above. The host provides
`members` as an array of `{layer, archive, policy}` objects and retains
the checkpoint digest separately. Each archive is a `Uint8Array`.

~~~js
const worker = await createSandbox({trust, store, timeoutMs: 60000});
try {
  await worker.refresh(catalog);
  await worker.openField(start, members);
  const paused = await worker.generate(start, {budget: 21});
  const first = await worker.generate(start, {
    resume: paused.checkpoint, sha256: paused.receipt.checkpoint_sha256,
  });
  const next = await worker.generate(edit, {
    resume: first.checkpoint, sha256: first.receipt.checkpoint_sha256,
  });
  if (next.receipt.status === 'complete') applyPatch(next.receipt.output);
} finally {
  await worker.close();
}
~~~

The worker reuses the prepared algorithms. Every request supplies its
own prior checkpoint. Use one worker per field graph with up to four
members, 16 MiB of archives, 128 MiB of aggregate guest linear memory
and one instance per member. Choose 1–256 evaluations per invocation.
A receipt and checkpoint together must fit the 24 MiB response limit.
A desktop checkpoint needs to fit the browser profile and use the
same [compiler guest](installation.md). Use small budgets to keep
interactions responsive. A timeout closes the worker. Restore the last
accepted checkpoint in a fresh worker. The data-only reader has no
executable field API.

### Upgrade a generator

The two releases of `sample.mosaic` expose the same public records and pure
`generate` function. [Version 1.0](../examples/packages/mosaic/lib.ink) uses
`std:generation` to evaluate the rules and build a search report. [Version
1.1](../examples/packages/mosaic-pick/lib.ink) computes the scores in Ink
and keeps the best allowed key, breaking ties by the smallest key. Use the
first when the algorithm needs reasons or rankings. The second illustrates
how an author can replace the algorithm without changing the host.

1. Compare the two public interfaces with `ink package compare`. Check the
   new archive, policy and publisher independently. A matching interface
   says nothing about the new scores, cost or permission to run.
2. Keep a copy of the accepted plan, authored rows, old archive identity
   and checkpoint. Bind the new release to layer 2 in a separate session.
   Old checkpoints, even partially evaluated ones, belong to the old graph.
   Start a fresh request with the same inputs and seed.
3. Review the new rows in the host. Commit the new package pins, checkpoint
   and trusted digest together on acceptance. Preserve the previous state
   on failure. Recheck admission before running either release again.

The [browser and Node tests](../tools/verify_web_sandbox.mjs) sign both
versions under one grant. They reject both kinds of old checkpoint and
compare regenerated rows and a four-cell edit against the original.

~~~sh
python3 tools/bench_generation.py /path/to/ink --fixture mosaic-pair \
  --exhaustive --sessions 9 --repeats 10
~~~

On an M4 Pro with the same release compiler and default grants, these are
medians from nine sessions of 50 calls per release in alternating order.
Times exclude startup. Allocation counts requested bytes per invocation.

| Implementation | Time | Wasm fuel | Allocation |
| --- | ---: | ---: | ---: |
| Full ranking | 12.378 ms | 24,801,026 | 331,439 B |
| Best match | 1.980 ms | 4,398,777 | 66,286 B |

Every combination of four colors or no value on each of four ports
matched an independent calculation. Peak fuel across those 625 cases
fell from 25,712,205 to 4,503,397. These results describe this particular
four-color rule. The [moving window test](../examples/regions/mosaic/README.md#check-an-offline-build)
also checks neighboring cells, eviction and reconstruction across worker
restarts. Its time includes loading a checkpoint and evaluating both layers.

### Reproduce the measurements

~~~sh
python3 tools/bench_generation.py /path/to/ink --fixture mosaic --exhaustive
python3 tools/bench_region_edits.py /path/to/ink --side 8 --workers 1
python3 tools/bench_region_edits.py /path/to/ink --side 8 --workers 2
~~~

On an M4 Pro using Rust 1.90, release opt level 2, LTO off and 16 codegen
units, the previous evaluator at `1cfeef7c` needed a higher call allowance
for mosaic. To compare both revisions, pass both binary paths to the
first script with `--call-fuel 60000000 --sessions 6 --repeats 16`.
That override is a benchmark input. The new example uses the ordinary
30 million fuel allowance.

| Metered call | Previous median | New median | Previous median allocated | New median allocated |
| --- | ---: | ---: | ---: | ---: |
| Fill, 150 calls per build | 5.007 ms | 3.708 ms | 158,926 B | 100,502 B |
| Mosaic, 480 calls per build | 22.264 ms | 12.038 ms | 951,414 B | 331,439 B |

These are medians of six session medians with alternating compiler order,
excluding startup. Fill used 25 repetitions per session at the normal grant.
Mosaic includes an authored override. All 625 combinations of four colors
and missing inputs agreed with an independent ranking calculation. Peak
mosaic fuel across those combinations fell from 51,975,836 to 25,712,205.
The language's expression and value charges are unchanged. Wasm fuel meters
the work of the interpreter itself. Borrowed lexical captures, reused type
annotations and direct validation of exact nested arguments reduce that work.

| Cold CLI run | Full rebuild | Single edit | Evaluations |
| --- | ---: | ---: | ---: |
| One instance per layer | 1,357 ms | 320 ms | 144 → 4 |
| Two instances per layer | 1,015 ms | 482 ms | 144 → 4 |

Each row uses five pairs on an 8 by 8 window including dependencies beyond
its edges. The measurements include command startup, metered compilation
in the host process and writing a new checkpoint. Two instances helped the
rebuild but made the small edit slower. Each edited checkpoint matched a
fresh rebuild byte for byte. A persistent Rust or web host can reuse the
admitted algorithms between requests.

### Reuse a region from Rust

An interactive host can keep the admitted processes alive and submit the
next edit with the last accepted checkpoint. [Workers::verified](desktop-sandbox.md#keep-a-region-open-for-editing)
takes a catalog client, plan and per-layer archive and policy. It binds
one OS process per instance to a shared pool and principal. It checks
catalog freshness before dispatch, before review and on return. Dropping
a session releases its processes. Replacing it never resets the pool.

Start with one worker per layer and put the session on a background thread.
Pass a cancellation flag to `generate`. Check `output.rows`, including
upstream cells, and `output.removed` against the host's rules. A rejected
proposal leaves your previous checkpoint usable. The host decides which
checkpoint to supply next. A pending checkpoint resumes only the original
request. After a fault, create a new session with current authority and
resume from your last trusted save.

The [field worker example](../examples/field_worker.rs) uses `Workers::local`
for the two unsigned example packages. It checks coverage, unique addresses,
authored rows, excluded colors and removals. Run from the repository root
with a bundled sandbox build and an absolute path to the matching CLI.

~~~sh
cargo run --locked --release --features bundled-sandbox --example field_worker -- /path/to/ink 1 9
cargo run --locked --release --features bundled-sandbox --example field_worker -- /path/to/ink 2 9
~~~

The two numbers select workers per layer and measured pairs. The example
alternates order after a warm-up. Each trial starts with identical saved
bytes from the same 144-cell field. One authored edit evaluates four cells.
Both paths include validation and encoding in memory. The fresh path also
launches, compiles and closes its processes. The retained path pays for
initial admission once, outside the edit timer. These are medians from
nine pairs per configuration on one M4 Pro with Rust 1.90.0 and the same
compiler guest on both operating systems.

| Host | Workers per layer | Fresh edit | Retained edit |
| --- | ---: | ---: | ---: |
| macOS arm64 | 1 | 494.4 ms | 26.9 ms |
| macOS arm64 | 2 | 923.4 ms | 26.3 ms |
| Ubuntu arm64 VM | 1 | 473.1 ms | 26.6 ms |
| Ubuntu arm64 VM | 2 | 906.2 ms | 26.8 ms |

Each measured proposal matched the other execution mode byte for byte.
Every edited checkpoint matched a clean rebuild, including across hosts.
This exercise excludes disk persistence, signed catalog checks, rendering
and queue time. Doubling the processes offered little benefit for this edit.

## Try the libraries

~~~sh
mkdir -p build
printf '[5,12,6]\n' > build/sample.json
ink run examples/generation.ink sample build/sample.json
printf '[5,3]\n' > build/bounds.json
ink run examples/generation.ink select build/bounds.json
~~~

The first call selects positions 2, 4, 6, 0, 8 and 5 in that order. The second
returns the three fitting candidates in key order 4, 8, 9 and reports why the
other two were rejected. See [the complete source](../examples/generation.ink).

~~~ink
import "std:random" as rng;
import "std:generation" as gen;

fn choose_variant(seed:u32,x:u32,y:u32)->Option<u32> {
    let stream=rng.stream_v1(seed,"variant");
    let here=rng.spatial_v1(stream,x,y,0);
    return rng.weighted_v1(here,0,[50,30,15,5]);
}
~~~

### Sequence contract

* Save the algorithm version, package and program digests, seed, stream names,
  spatial coordinates and logical draw slots. Changing a stream name or slot
  explicitly addresses a different draw. Adding draws in another stream leaves
  this one alone. Preserve names as exact UTF-8 without normalization.
* Version 1 uses wrapping U32 arithmetic. The mixer is the MurmurHash3 32-bit
  finalizer. The counter step is 2654435769. Names use a seeded FNV-1a fold
  followed by the mixer. Spatial keys nest draws in X, Y, Z order, using
  two's-complement coordinate bits. A hash can collide. Use complete addresses
  for identity. Never use this sequence for secrets or authentication.
* `below_v1` draws in [0, bound). It rejects the short residue interval before
  reducing modulo the bound, with at most 64 attempts per slot. Zero bounds
  and exhaustion return None. `weighted_v1` returns a position. A total of
  zero or a U32 overflow fails. A zero-weight position never wins.
* `sample_v1` performs a partial Fisher-Yates shuffle over positions. It
  returns None for invalid counts, sizes above 1,048,576 or a failed draw.
  The prefix of a longer sample matches a shorter sample from the same seed.
  Execution and memory grants can impose smaller practical limits.

## Constraint search

A rule has an explanatory ID, a hard flag and a weight. Reuse the same ordered
rules with different predicates. A candidate carries a stable tie key and a
Boolean per rule. Missing or extra results invalidate it. Failing a hard rule
vetoes it. Passing a soft rule adds its weight as a U64. All misses remain in
the score report. Ties go to smaller keys, then earlier positions.

`search(rules, candidates, visits, keep)` visits the specified prefix, retains
the best valid scores and marks a truncated search. The maximums are 256 rules,
4,096 visits and 64 retained results. Oversized requests fail with None.
Candidate construction happens before search. Bound it separately, for example
by passing the child budget from `reserve(parent, want)` to a bounded
`repeat_until`. Use the returned parent for further reservations. The split
charges the full reservation and reduces child depth. This API helps trusted
algorithms plan work. Metered execution enforces resource limits independently.

## Host integration

[The sample package](../examples/packages/fill/lib.ink) implements a complete
generator. Each port is the sorted row collection at one declared input
offset, including an empty collection when nothing is present. The only output
is a set of rows for the current address. A host can encode its own checked
schema in the words and must validate domain-specific values before applying
them. An output cannot redirect a write into another cell or layer.

~~~sh
ink package lock examples/packages/fill
ink package pack examples/packages/fill -o build/fill.inkpkg
ink sandbox inspect build/fill.inkpkg
~~~

Pin the archive digest in **host-owned** policy after review. Each sandbox
instance has its own memory and fuel limits. Reserve enough resources for the
whole pool and cap the number of active packages at the application level.

~~~rust
use std::sync::atomic::AtomicBool;
use verified_language::generation::*;
use verified_language::sandbox::Policy;

fn generate(archive: &[u8], policy: Policy) -> Result<Field, String> {
    let mut algorithms = Algorithms::default();
    let revision = algorithms.package(1, archive, policy, "generate", 2)?;
    let stage = Stage {
        layer: 1, revision,
        inputs: vec![Tap { layer: 0, offset: [0, 0, 0] }],
    };
    let mut field = Field::new(9, [0], vec![stage], Limits::default())?;
    field.write(Address { layer: 0, cell: [0, 0, 0] },
        vec![Row { key: 11, words: vec![77] }])?;
    field.demand(&[(1, Region { low: [-2, 0, 0], high: [2, 0, 0] })])?;
    let cancel = AtomicBool::new(false);
    let mut job = field.start();
    loop {
        match job.advance(&field, &algorithms, 2, 2, &cancel)?.status {
            Status::Pending => continue,
            Status::Cancelled => return Err("cancelled".into()),
            Status::Complete => break,
        }
    }
    let edits = job.commit(&mut field)?;
    assert_eq!(edits.len(), 5);
    Ok(field)
}
~~~

### Recomputing a moving window

* Declare input layers and a topological list of producers. A tap can read
  an input or an earlier stage at a fixed signed offset. The ordered ports
  are the complete read set. Use a set of neighboring taps for spatial filters.
* `demand` replaces the visible output regions and expands them backwards to
  include all needed neighbors. Bounds are inclusive. Overflow and excess
  demand fail before publication. Moving the window unloads departed cells and
  returns their identities. Empty regions can be unloaded by passing an empty
  slice. Authored inputs are independently owned and may be released by writing
  empty rows.
* `write` compares normalized rows and marks affected consumers. `invalidate`
  marks a region explicitly. `revise` marks a whole stage when the pinned
  algorithm changes. Changed outputs propagate to later stages. Equal
  collections stop propagation, while a transition from nonempty to empty
  still notifies readers.
* A job consumes a host-selected maximum number of evaluations per advance.
  It can pause and resume in memory across frames. A cancellation flag is
  checked at batch boundaries. Clear it to resume or drop the job to abort.
  A new edit, window, invalidation, revision or competing commit makes stale
  jobs ineligible. An optional checkpoint preserves a partial job across
  processes. Hosts can also recreate the field from inputs and revisions.
* A field-scoped identity is the full layer, signed cell and authored row key.
  Preserve those keys across edits. Commit reports sorted inserts, updates and
  removals. Persist edits and user changes separately from reproducible output.
* A trusted callback must be deterministic and side-effect free. Pool size
  affects throughput only for successful pure calls. One instance runs at most
  one invocation per cancellation interval. Worker errors reject the batch.
  Earlier provisional batches stay inside the job. A host must address
  failures before retrying. A metering failure can disable a faulty instance.
  Single-threaded Wasm uses serial evaluation.

See [scheduler tests](../tests/generation_jobs.rs) for cancellation, sparse
edits and comparison with a complete rebuild. Run
`cargo run --locked --release --example generation_bench` to time a 96 by 96
output window and its read dependencies. The benchmark checks the entire
collection after every edit outside the timer and compares final digests.

### Durable pause and restart

~~~rust
use verified_language::generation::{Algorithms, Checkpoint, Field, Job, Limits};
use verified_language::LangResult;

fn pause(field: &Field, job: &Job) -> LangResult<Checkpoint> {
    job.checkpoint(field, 8 << 20)
}

fn restart(bytes: &[u8], trusted_digest: &[u8; 32], approved: &Algorithms)
    -> LangResult<(Field, Job)>
{
    Job::resume(bytes, trusted_digest, 8 << 20, Limits::default(), approved)
}
~~~

Persist the bytes in storage of your choice. Bind the returned SHA-256
digest to a **separately trusted** record with the save generation, instance
and content policy. Switch the record only after the bytes are durable.
Recover the previous record on a failed write. An embedded or user-supplied
checksum alone cannot authenticate a generated result. For an untrusted
import, load only validated inputs and regenerate. Protect private content
in the checkpoint with the same policy as the main save.

Before resuming, recheck package authorization and register the algorithms
again. The format includes the seed, source layers, ordered stages, taps,
revisions, authored rows, demanded cells including halos, accepted results,
dirty flags and speculative changes. It carries no code, VM state, worker
identity, resource policy or storage address. The supplied byte and field
limits can be stricter than the original limits. An unknown version, bad
digest, unavailable or changed revision, inconsistent dependency, invalid
frontier or excess budget rejects the load. This applies even to completed
stages. A host should still enforce the active policy before publication.

Version 1 starts with `INKGEN`, a zero byte and a version byte of 1. Counts,
keys, lengths, layer IDs, coordinate bits, seed and payload words are
little-endian U32. Revisions use length-prefixed UTF-8. Stages retain their
declared topological order. Addresses, cells, source layers and row keys use
their canonical ascending order. Each demanded cell carries one flag byte
for dirty, accepted rows and provisional rows. An empty provisional
collection expresses removal. The decoder derives the remaining work in
stage and cell order using the completed evaluation count and changed
parents. It never invokes a generator while restoring.

The returned field still exposes only accepted data. Call `advance` on its
paired job with any supported worker count and a new evaluation budget, then
`commit` when complete. A new edit makes a recovered job stale. For a field
with no active transaction, use `field.start().checkpoint(&field, cap)`.
To abandon provisional work on recovery, drop the job and start a new one.

~~~sh
cargo test --locked --release --test generation_jobs
cargo run --locked --release --example checkpoint_bench
cargo run --locked --release --example checkpoint_bench -- --metered
~~~

On an M4 Pro, release opt level 2, LTO off, 16 codegen units, one worker,
checkpoint at 75% of evaluations. Values are medians of run medians in
milliseconds. The trusted test uses five runs of 21 samples. The metered
test uses three runs of five samples. Both exclude admission and storage
I/O, use one warmup and compare the full field digest and edit list.

| Workload | Checkpoint bytes | Rebuild | Encode | Restore only | Restore and finish |
| --- | ---: | ---: | ---: | ---: | ---: |
| 18,820 cells, two trusted stages | 470,728 | 11.635 | 2.480 | 6.428 | 11.088 |
| 64 cells, metered fill package | 1,809 | 633.908 | 0.016 | 0.021 | 159.140 |

The initial decoder repeated downstream traversal in a second pass and
took 10.877 ms on the larger field. Reconstructing the queue while reading
reduced that cost. Skipping duplicate scheduling when a layer is already
fully dirty also reduced a fresh build from 15.239 to 11.635 ms. When
callbacks are cheap, encoding and restoring a large field can cost more
than rebuilding it. Checkpoint for durability or to preserve expensive work.
