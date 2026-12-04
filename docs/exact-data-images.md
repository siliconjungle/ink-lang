# Exact finite data-image prototypes

The explicit JavaScript build path can replace supported immutable literal sites
in one unchanged checked module with ordinary closed Ink generators. This is an
unadopted development feature. Runtime performance selection is still required;
small or irregular assets can grow or run slower.

`core::data_images::check` is the only seal constructor. It finds the actual
source expression through the core visitor, reconstructs its lexical/contextual
type and accepts only literal `List<u32>` values. It checks an ordinary stateless
generator module with a zero-argument `List<u32>` entry, executes it through the
independent reference evaluator and compares every typed word. A changed tail,
length, source, type, entry or invalid path rejects. No prefix, digest, name or
producer verdict admits an image. This checks finite data correspondence, not a
general rewrite theorem or emitted JavaScript correctness.

The original source bytes, public exports, complete logical metadata and source
identity remain intact; artifact digests change. The JS emitter inserts a private
provider call at each checked literal site. It preserves the original branch and
returns fresh data on every construction. Identical checked generator/entry bytes
may share a provider module, while their returned lists remain separate. No
mutable host input, retained decoded array, extra unique-storage fact or source
numeric premise is introduced. Destination calls copy the fresh result and leave
unused destination tails alone. Optional helper expansion that copies a source
expression can retain ordinary literal emission.

Runtime owns bundle assembly: the main module imports every emitted provider;
each provider and its complete metadata sidecar is written alongside it. The main
plan sidecar lists provider names, byte lengths and artifact digests. Complete
artifact comparisons must count the main module, main sidecar and all listed
provider files. Installed compiler/Node prerequisites are disclosed separately.

## Explicit build

```sh
ink emit-data-image-sites program.ink -o sites.json
PYTHONPATH=planner:knowledge python3 -m ink_planner.data_images \
  --compiler target/release/ink --source program.ink \
  --library knowledge/libraries/procedural_words.ink --output candidates
ink build program.ink --target javascript \
  --data-images candidates/images-0.json -o build/program.mjs
```

The proposal command does not select a winner. Its index can contain no candidates,
leaving the ordinary build. Packet generator paths resolve relative to the packet:

```json
{"schema":1,"checking_fuel":10000000,"images":[
  {"function":"asset","path":[],"generator_source":"generator.ink","entry":"make"}
]}
```

The explicit path currently excludes stateful modules, semantic selections,
physical plans, initial-state packaging and non-JavaScript consumers. These forms
reject rather than ignoring the option. Unsupported literals remain ordinary
through proposal discovery; an invalid explicitly requested site rejects.

Bounds remain fixed: 64 sites, path depth 64, 65,536 aggregate typed-analysis
visits, 1,048,576 literal words, 10 million shared evaluation-fuel units, 1 MB per
generator/4 MB total generator bytes, 64 functions per generator and 4 MB total
emitted provider JavaScript. Discovery has the same site/word/visit bounds.
Existing source, callback, target and ABI limits still apply. Exhaustion supplies
no semantic fact and automatic selection must retain the ordinary candidate.

Current tests cover complete wrapping values and negative checks in the isolated
core; CLI replay, unchanged root exports/metadata, source getter multiplicity,
fresh owned results, shared providers and destination tails execute in Node.
The earlier 33-case generator reference/native/JS/Rust-Wasm conformance remains a
separate receipt. The complete isolated core suite and the real planner/compiler
proposal integration now pass. The integrated 12-cell acquisition retains all
100 process observations and 700 warm rounds in
[the complete bundle report](../bench/four-expansions/DATA-IMAGE-RESULTS.md).
Large regular cold assets win; small assets, build time and several warm controls
lose. Independent package publication and automatic selection remain pending;
no production default is adopted.

The staged standalone core package now also passes complete testing from a fresh
private checkout and target directory. Its exact tree and source are recorded in
[the independent receipt](../bench/four-expansions/private-core-receipt.json).
Main integration and its complete CI gate remain pending with the active goal.
