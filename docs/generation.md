# Reproducible generation

Use ordinary Ink modules for your algorithm. Put boundaries, resource grants and
persistent collections in the host. A community author can supply the entire
selection algorithm as an ordinary package with a single pure export.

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
