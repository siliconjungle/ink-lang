# Separate-library checked value reuse

The acquisition uses three separately emitted libraries over the existing
`SortedWords` interface, with an ordinary bounded lower-bound query authored in
knowledge. It compares object materialize/capture, compact wire encode/decode,
checked private links, and Ink's existing whole-source linking. The logical
queries and inputs are identical. This is one interface/pipeline family, not a
general language performance result.

`value_link_probe.py` retains 320 fresh-process sessions over five sizes,
zero/one/32 calls, and a 300-distinct-input churn control, with five rotated
process rounds. All 9,300 query results match independent host membership;
distinct keys also match the reference interpreter. Separate conformance covers
exact float bits, failure retry, dynamic requires, owned outputs, getter order,
private handle admission, source changes and cache exhaustion. Actual predicate
invocations are counted in conformance, outside timing.

Median complete session times include import, initial capture, every call,
output consumption and explicit link-cache clearing:

| Words / calls | Object | Compact wire | Checked links | Whole source |
|---|---:|---:|---:|---:|
| 4 / 1 | 11.56 ms | 12.33 ms | 11.85 ms | 4.72 ms |
| 64 / 32 | 12.51 ms | 14.89 ms | 12.10 ms | 4.94 ms |
| 4,096 / 32 | 20.68 ms | 33.94 ms | 14.00 ms | 5.63 ms |
| 16,384 / 1 | 16.55 ms | 20.42 ms | 16.11 ms | 6.29 ms |
| 16,384 / 32 | 32.53 ms | 70.93 ms | 15.61 ms | 6.50 ms |
| 64 / 300 distinct inputs | 16.62 ms | 22.34 ms | 17.04 ms | 6.66 ms |

Whole-source linking is faster in these cells and deploys fewer bytes. Checked
links help when separate modules are required and an immutable input is reused.
They add 4,660 uncompressed bytes / 1,666 gzip bytes to the complete separate
bundle (all module bodies, sidecars, entry and manifest). Whole-source deployment
is 342,416 bytes / 53,474 gzip bytes, versus 884,051 / 148,456 for linked libraries.
Single build observations are 35.1 ms object, 33.8 ms linked, 17.8 ms whole source;
these are acquisitions, not timing confidence or a build-speed claim.

At 16K words / 32 calls, median process RSS is about 73.8 MiB object, 81.9 MiB
wire, 68.2 MiB linked and 64.9 MiB whole source. This includes the host oracle
and module cache. Link ABI charges are separate logical numbers. The churn
control fills both 256-admission caches, then uses ordinary fresh captures;
each reports 300 misses and no hits. No limit is raised.

Measurements use Node 26 on a shared macOS host with warm filesystem state.
Node process startup and oracle allocation precede the measured boundary;
post-session detachment checks follow it. No default is changed. The following
execution-cost acquisition separately includes cold checking/builds and held-out
processes, rather than treating these session timings as complete build costs.

Raw observations, complete artifact identities and input fingerprints are in
`value-link-results.json`. Reproduce with:

```sh
python3 bench/four-expansions/value_link_probe.py \
  --compiler target/release/ink --output .runtime/value-links-reproduction
```

## Coherent package recheck

A second 320-session run with the coherently pinned compiler is retained in
`value-link-results-v2.json.gz`. Separate-library artifacts are byte-identical to
the first run. Host load varied substantially: the 16K / 32-call medians are
99.04 ms object, 188.71 ms wire, 45.06 ms linked and 18.83 ms whole source.
The small/churn controls still include losses. These runs are separate evidence
sets; their absolute times are not pooled into a compiler regression claim.
