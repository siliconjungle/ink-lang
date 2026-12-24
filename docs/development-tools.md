# Editing and testing Ink

These commands are for a trusted development workspace. Use the
[restricted package host](sandbox.md) to check and run community uploads.
A syntax cache, a language server or a generated module is never an admission
boundary for downloaded code.

## Local CLI and agent workflow

Start with [Writing Ink](writing-ink.md). Each complete program in that
guide runs as a compiler regression test. The [standard library](standard-library.md)
describes each indexed declaration, including the preconditions of helper functions.

~~~sh
ink guide
ink guide constraints
ink reference weighted_v1
ink reference clamp --package examples/packages/counter
ink examples weighted_v1
ink check examples/generation.ink --json
ink test examples --list
ink test examples/generation.test.ink
ink targets examples/generation.ink
ink dev examples/generation.ink
~~~

* `ink new demo.palette` creates an offline, versioned example package
  in a new directory. Supply `-o DIRECTORY` to choose another location.
  The parent must exist. The returned JSON lists the files and next
  argument vectors to run **inside** that directory. Only `lib.ink` ships
  in the starter archive. The host remains responsible for approving any
  code it loads.
* `guide [SEARCH]` prints the writing guide as Markdown, filtering whole
  sections by a case-insensitive substring. Use `reference` for JSON.
* `reference` returns JSON with surface syntax sections, type and keyword names,
  fixed primitives, standard library declarations, source signatures, docs and
  locations. Search is a case-insensitive substring match. The reference is
  built from the same embedded modules the compiler imports. Every built-in
  name has `kind` and `overloads`. Each form supplies a label, ordered
  parameters with names and types, result and documentation. The legacy
  `signature` field is just the original fixed-primitive default and can be
  null. Prefer `overloads` for editor or agent use. The numeric families are
  generated from the core tables. Generic forms retain their type variables
  and constraints. Run the checker on the actual use to resolve them.
* The `syntax` array includes the writing guide, followed by the existing
  proof syntax reference. `reserved_functions` lists built-in names that
  cannot name a root pure function, for example `choose`. Keyword and method
  names follow their own rules. Both arrays respect the search term.
* When `action_only` is true, a method is unavailable in a pure `fn`.
  The editor omits such completions inside a recognized function but keeps
  hover help for a method already written there. For example, a pure function
  handles `None` with `match` instead of the action method `Option.unwrap_or`.
  A false flag alone does not establish that a use is well typed.
* Search `methods` by name, receiver pattern or documentation. For example,
  `ink reference put_many` shows the arguments, return type and direct
  `receiver_access` of the table operation. Only checked effects establish
  the complete permission request. A signature cannot grant access.
* `reference SEARCH --package PATH` accepts a package directory, checked archive
  or exported interface. It lists public APIs, including pinned dependencies
  for a package tree. An interface alone is documentation and cannot grant
  permissions. `examples` searches the filenames and full text of bundled
  top-level examples.
* `check SOURCE --json` returns a versioned result on stdout, including the core
  identity and source hashes on success. Failures return a nonzero exit status
  and a diagnostic with code, message, details, path and, where known, one-based
  `line` and Unicode scalar `column`. `end_line` and `end_column` give the
  one-based exclusive end when a complete expression is available. A missing
  location is null. The accompanying text retains the declaration for context.
* `test [PATH]` finds `*.test.ink` and `*_test.ink` files in sorted order. It
  skips directory symlinks, hidden directories, build output, vendor and
  node_modules. A named file is checked directly. Each root declaration named
  `test_*` must be a pure Bool function with no argument, or with one
  `seed: u64`. A seeded test runs with seeds 0 to 7 and stops at its first
  failing seed, which the report gives as `seed` with a `replay` token such
  as `it1-5-test_small`. `--seed N` runs one seed, `--seeds FIRST:END` a range
  of up to 65,536, and `--replay TOKEN` only that test and seed. A token names
  the seed and the test, not the source, so it replays against the current
  file. Each seed has the full fuel allowance; `fuel` is the total used. A false result, check
  failure, exhausted per-call evaluation fuel or empty suite fails the command.
  The JSON report includes fuel and per-case status. See the
  [generation tests](../examples/generation.test.ink).
* `targets` calls the literal Rust, JavaScript, Wasm and GPU lowerings. Its
  report includes emitted source sizes and the GPU manifest's capabilities
  and fallback reasons. Native linking and device execution are separate tests.

## Allocation counts

Set `INK_ALLOC_STATS=1` and an ordinary command ends by printing one line on
standard error:

~~~sh
INK_ALLOC_STATS=1 ink build examples/json/main.ink --target javascript -o build/json.mjs
# {"ink_alloc_stats":{"allocations":813867,"peak_live_bytes":7344708,"reallocations":9287,"requested_bytes":109422563}}
~~~

The counts cover requested Rust allocations from the start of `main`. They are
the same on every run of the same compiler and input, so they can be compared
without a quiet machine. `tests/allocation-budgets.json` records the count for
a few commands, and the `development` tests fail when one is exceeded by more
than its headroom. Counting made one measured JavaScript build about 44%
slower (554 ms against 386 ms); without the setting nothing is counted and
timings are unchanged. An isolated sandbox worker never counts: its heap is
metered instead. Counts say nothing about speed on their own; treat a large
change as a reason to measure.

## Recovering an expression from an error

For example, consider a module that exports this function on line 3.

~~~ink
fn answer()->u32{return false;}
~~~

Checking a client that imports it reports the **original module path**,
line 3, columns 25 through 29, with exclusive end column 30. This selects
the five characters of `false`. A language server client receives zero-based
UTF-16 coordinates for the current buffer. With non-BMP characters before
the error, the UTF-16 column can differ from the CLI's scalar column.

After a semantic failure, the compiler repeats the ordinary check and
requires the same error. It follows the failing expression through the
enclosing function, query, change or keep, then looks for corresponding
source spans in the original file. Imported qualifiers are mapped back
through the expansion table. Identical expressions are disambiguated by
their occurrence in the declaration. Parentheses do not introduce extra
occurrences. When specialization or a rewrite obscures the source, a
development check can replay elaboration against the original buffers.
It records the range of each written expression and follows the changes
through qualification, generic instantiation and value-state lowering.
For example, a state read expands into a table lookup and a default. The
generated key points back to the state read, even when the author also
wrote a zero in the same expression. A generic call with too many type
arguments highlights the complete call in the file where it was written.

This second pass must reproduce the original program bytes or elaboration
error. If it cannot establish a range, it keeps the enclosing declaration
or file. This can happen for an error outside an expression, a structural
limit or an unsupported rewrite. The observation pass has its own work
and storage limits. It is never needed for successful ordinary checks.

The probe neither repairs terms nor changes their type. The serialized
program, optimization inputs and save format contain no diagnostic addresses.
For a restricted package, recovery consumes the same compilation budget as
the failing check. Tight limits can end compilation before location recovery.

Run the editor round-trip benchmark to check both latency and exact selection.
It alternates an invalid final expression with a repair. The same literal
appears twice and a non-BMP character precedes it on the same line.

~~~sh
python3 tools/bench_editor_protocol.py target/release/ink --edits --declarations 512 --rounds 21
~~~

Six alternating release runs per build on an Apple M4 Pro (optimization level
2, no LTO) compared the medians of 21 invalid edits and their repairs per run
against `e95b378d`. The exact second literal was selected on 126/126 errors,
up from 0/126. The cost of recovering the range was visible on invalid edits,
which went from 1.98 to 2.58 ms. Repairs took 2.31 and 2.34 ms respectively.
Both builds returned the same 113 program identities and eight primary
errors for the 121 top-level `examples/*.ink` files in that checkout.

## Language server

Run `ink lsp --stdio` for a subset of
[Language Server Protocol 3.17](https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/).
Configure a client to use this command for `.ink` files. The server uses
Content-Length framing, incremental UTF-16 edits, per-document versions,
unsaved file overlays, diagnostics, document and open-workspace symbols,
completion, hover, signature help and definition. Imports in the editor are restricted to
local Ink files inside the opened roots. Supplying an unsaved buffer does
not write the file.

Start a line with `import "` for standard modules, or type an imported alias
followed by a dot for declarations. Source declarations can be suggested even
while a body is being edited. Explicitly typed parameters and local bindings
provide fields on local and imported records and narrow the available
collection methods. Locals inside a completed block leave the suggestions.
Argument help handles built-ins, methods and source callables including
imported declarations. Nested calls, lambdas, strings, comments and list
or record literals do not shift the enclosing argument number. These
are lexical hints. An unresolved receiver may show several candidate
methods. Alias expansion, arbitrary expression type inference, rename
and registry traversal are outside this protocol.
A standard module can jump to disk when its checked-out source matches the
embedded text. The compiler always resolves `std:` modules from its own build.

### Editor measurements

Run `python3 tools/bench_editor_protocol.py target/release/ink` to time
requests through the real stdio transport. The fixture opens an unsaved
document with 2,048 declarations and non-BMP comments. It checks every
symbol position, the last declaration's hover and a workspace lookup.
The timer includes response transmission and excludes Python JSON parsing.

On an M4 Pro, release opt level 2, 16 codegen units and LTO off, the medians
of five alternating runs with 11 warm samples per request were as follows.
The change indexes source coordinates in one pass and retains outlines
only for the lifetime of an open document version.

| Operation | Before, ms | After, ms |
| --- | ---: | ---: |
| Open through first diagnostic | 13.810 | 14.500 |
| Document symbols | 52.664 | 15.375 |
| Hover at last declaration | 14.552 | 0.161 |
| Workspace lookup | 14.481 | 0.087 |

This measures repeated editor reads. The initial open still includes a
complete check. A change or close drops the old document index.

## Live evaluation and replay

`ink dev SOURCE` does a direct checked load without searching for optimizations.
For a persistent process use `ink dev SOURCE.ink --stdio`. It writes a startup
result followed by one JSON response for each input line. It reads local
imports and allows edits in a private overlay. Paths in requests are relative
to the source directory. A CLI transcript for the sample counter follows.

~~~sh
ink dev examples/packages/counter/lib.ink --stdio <<'REQUESTS'
{"op":"call","entry":"add","arguments":[3]}
{"op":"call","entry":"clamp","arguments":[115]}
{"op":"reload"}
{"op":"history"}
{"op":"rewind","keep":0}
{"op":"edit","path":"lib.ink","source":"module Counter; fn clamp(n:u32)->u32{return n;}"}
{"op":"close","path":"lib.ink"}
{"op":"reset"}
REQUESTS
~~~

The syntax cache compares exact source text, expanded text and imported record
sets. Each refresh enforces token, file, import and visibility limits again,
links the sources and elaborates the surface language. The editor and language
server keep the last successfully checked module in memory. They report
`reused_bodies` and `inferred_bodies` for the pure function typing pass in
the `dev` cache statistics. A new session starts with no witnesses.

Core's `CheckedModule::recheck` accepts an immutable checked module and the
edited program. It reuses a pure function's typing judgment only for an equal
body and matching module, IDs, enums and ordered function signatures. If a
record changes, core rechecks any body constructing or annotating that record.
An exposed change in a signature or a field of an unchanged record disables
reuse for the program. This allows private loop records to change without
invalidating unrelated functions. Reordering or adding functions also forces
full inference. Global checks still run, including recursion, ownership,
state, effects and contracts. Cache counters, file timestamps, content hashes
and caller-supplied metadata carry no authority. Importing serialized bytes
performs independent admission. Published guests take the ordinary check path.

A revision becomes active only after checking and replaying the stateful history against
a fresh runtime. Results, events, versions and commit decisions must match.
A failed reload preserves the previous runnable revision and the new edit
for repair. History holds at most 10,000 stateful invocations. Pure previews
are stateless and skip stateful runtime setup. Replay has no external event dispatcher. `rewind` reconstructs
the prefix and truncates subsequent calls. `reset` accepts an explicit fresh
state after an incompatible edit. Use [schema migrations](portable-data.md)
for persistent application data.

## Reference debugger

Use the local debugger for source you trust. It runs the checked reference
evaluator, including pure functions inside transactions. It can show repeated
calls, tail calls and discarded results even if a production build optimizes
them away. A branch that did not execute has no events. For downloaded
packages use the [restricted host](sandbox.md).

~~~sh
ink debug examples/packages/counter/lib.ink add '[4]' --limit 8192
ink dev examples/packages/counter/lib.ink --stdio <<'REQUESTS'
{"op":"call","entry":"add","arguments":[3]}
{"op":"debug","entry":"add","arguments":[4]}
{"op":"step","mode":"in"}
{"op":"step","mode":"back"}
{"op":"step","mode":"continue","file":0,"line":6}
{"op":"step","mode":"over"}
{"op":"step","mode":"out"}
{"op":"step","mode":"reverse_continue","file":0,"line":8}
{"op":"step","mode":"seek","index":0}
{"op":"trace"}
{"op":"history"}
REQUESTS
~~~

The live counter is still 3 after inspecting the preview of 7. An explicit
`call` is required to apply a transaction. A stateful preview restores a
private checkpoint, runs the ordinary transaction once and discards the
copy. Its `reply` includes proposed events, commit status and version.
The debugger never delivers those events. Stepping only moves a cursor
through the recording. No operation is re-evaluated. A successful reload,
reset, call or rewind clears the preview. Failed edits preserve the previous
checked source buffers and their preview.

The one-shot command and `trace` return `ink-reference-trace-v1`. Each event
has a site index, dynamic visit number, parent event, exclusive subtree end,
outcome and optional value. Entry order and event indices start at zero.
Visit numbers start at one. The initial `debug` response and each step show
the current event, source site and ancestor indices. `over` skips the current
subtree. `out` skips the enclosing subtree. `back` moves one event toward
the start. `seek` accepts any index through the end marker. A breakpoint
selects the next or previous written expression starting on a line in the
specified file. File indices start at zero and default to the root. Lines
and optional Unicode scalar columns start at one. Missed breakpoints leave
the cursor in place. Each site also provides an exclusive byte interval
and a zero-based UTF-16 range for editor clients when a location is known.
Compiler-generated operations carry `generated: true` and can share a
location with their enclosing source operation.

The default recording holds 8,192 expressions. Set `limit` between 1 and
65,536. Reaching the limit sets `truncated` and keeps the checked result
and fuel behavior. Previews of individual values are bounded to 1,024
encoded bytes with a combined 1 MiB budget. Large values can be omitted.
Check `value_omitted` to distinguish an omission from a JSON null. Buffers
and maps report lengths. The final reply is separate. Treat recordings as
private because they can contain program text, arguments and player state.

To measure normal execution, debug recording, cursor movement and exact
ranges on a paired set of failed edits and repairs, run
`python3 tools/bench_reference_debug.py OLD_INK NEW_INK --rounds 51`.
This test checks every visit to an expression in a 256-iteration loop
and verifies that a shortened recording returns the same result.

On an M4 Pro, five runs of 101 alternating pairs against `558a26a7`
gave the following medians of run medians. Both binaries used the same
release settings, optimization level 2, 16 code generation units and LTO
disabled. The ordinary evaluator borrows a checked argument signature
and reuses loop binding names. It validates matching integer and Boolean
variants directly. Only the tracing instantiation records expression
visits. The measured timings include a local JSON request and reply.

| Operation | Previous | With reference debugger |
| --- | ---: | ---: |
| Ordinary 256-iteration call | 128.71 µs | 108.25 µs |
| Preview of 1,794 observations | unavailable | 253.67 µs |
| Seek to middle of recording | unavailable | 14.12 µs |
| Exact ranges on four difficult diagnostic cases | 0 of 2,020 | 2,020 of 2,020 |
| Failed edit in this sample | 120.27 µs | 232.25 µs |
| Successful repair | 101.04 µs | 100.58 µs |

These four cases target specialization, elaboration and generated
literals. Replaying the failure to obtain precise locations costs time.
These measurements cover one edit pattern and one reference workload.

## Source maps

~~~sh
ink build examples/generation.ink --target javascript -o build/generation.mjs --source-map
ink build examples/generation.ink --target rust -o build/generation-rust --source-map
ink build examples/generation.ink --target wasm32 -o build/generation.wasm --source-map
ink build examples/generation.ink --target native -o build/generation --source-map
ink build examples/generation.ink --target webgpu -o build/generation-gpu --source-map
~~~

Source builds can request adjacent [version 3 maps](https://tc39.es/ecma426/).
Mappings cover surviving declarations, compute entries and unambiguous
direct calls. Source
positions use UTF-16 columns. The extra `x_ink` field has a generated file
digest, checked core identity and explicit zero-based entries. A JavaScript
file gets a `.map` sidecar. A generated Rust project gets `src/lib.rs.map`,
including the `.project` sibling of a native executable. Use the platform
debugger's Rust source location for native lookup. A Wasm binary uses
single-line byte offsets obtained by reading the final name and code sections.
The GPU bundle gets maps for generated entry shaders and the top-level CPU
sources. The sidecars can be loaded explicitly by tools without modifying
program bytes or inserting URLs.

`ink emit-shader` supports [maps for each graphics backend](graphics-source.md#finding-an-emitted-shader-in-the-ink-source).
`ink build-render` maps its emitted WGSL. [Application maps](applications.md#debugging-generated-code)
are kept in a separate debug directory outside the served browser files.

For example, the generated JavaScript, Rust and Wasm can point to the
`stream_v1` in `rng.stream_v1(seed,name)` on line 6 of `examples/generation.ink`.
That points to the caller's original file and identifies the callee as
`ink.std.random.stream_v1`. The loader supplies the resolved alias, so
imports with the same short name remain distinguishable.

A call must be unique for its caller and target in the original text,
checked body and emitted body. The Wasm path decodes the final direct call
instruction and resolves its function index. Other paths recognize the
emitted call identifier in the corresponding function body. One-field
segments stop the mapping after the identifier or instruction. A `call`
row in `x_ink.entries` includes the linked `caller`, the callee in `linked`
and exclusive `original_end` and `generated_end` positions. Repeated calls,
an unsupported emitted form or a different selected core get no speculative
call locations. A map with calls uses `declaration+call` granularity.

Use an independent Node reader to check the end of every call and the digest
of every artifact. Run from this checkout, with the Rust Wasm target installed.

~~~sh
INK_TEST_WASM=1 INK_KEEP_TEST_MAPS=1 cargo test --locked --test development map
node tools/verify_source_maps.mjs build/dev-maps/program.mjs build/dev-maps/rust/src/lib.rs build/dev-maps/compiled.wasm
~~~

Against `82604bbd` on an M4 Pro, the generation fixture went from 34 to
50 JavaScript mappings and 23 to 41 Rust mappings. Six alternating runs of
15 builds per binary and target, with one warm-up each (release, opt-level
2, no LTO), showed median end-to-end times of 25.71 to 26.24 ms and 16.67
to 17.13 ms respectively. Sidecars grew from 16,070 to 20,315 and 13,230
to 18,157 bytes. The JavaScript and Rust sources generated in each pair
were byte-identical. These are local CLI timings including startup.

Mapped binary builds request preserved function boundaries. This can change
optimization and timing. Use ordinary builds for performance measurements.
Inlined or eliminated declarations, internal helpers, anonymous expressions
and specializations without a corresponding source declaration have no
invented location. A binary stripped of all Ink symbol names cannot produce a
useful Wasm map. Maps embed original source text, including private definitions.
Keep them separate from public packages unless that disclosure is intended.

Run `cargo test --locked --lib --test development` for the protocol, cache,
diagnostic, reload, API and map tests. Set `INK_TEST_WASM=1` for a real Wasm
build as well. `cargo run --release --locked --example editor_bench` compares
21 alternating fresh and one-file reload checks over 257 files. The benchmark
requires identical checked program identities on every pair and checks that
each edit reuses 511 of 513 pure bodies. The edited cap and the generated loop
using the private record are inferred again. For invalid edit and recovery
cases, run `cargo test --locked --manifest-path core/Cargo.toml --test recheck`.
