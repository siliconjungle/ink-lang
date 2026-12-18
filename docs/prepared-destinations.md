# JavaScript call boundaries and prepared destinations

Ink emits fixed-arity representation adapters for scalar-result public calls,
owned calls and destination calls at ordinary exact arity. Collection/record-returning
public calls keep the established compact adapter after a fresh Chrome process
exceeded the forecast regression budget with the broader specialization.
Inputs convert once, from left to right, before the original contract check and
body. Ordinary and owned calls keep their existing result representations.
Entries requiring no conversion or contract remain direct functions. Unusual
arity retains the previous variadic path. Tables exceeding 262,144 adapter bytes
retain compact generic adapters; this optional mechanism does not raise source
admission limits.

A single scalar conversion cannot revisit an input object. That path omits
conversion memo allocation. Multiple converted object inputs and converted composites
retain an invocation-local, schema-specific memo, including repeated tagged
float inputs. No mutable host object is retained across calls.

## Explicit prepared output storage

```javascript
const codec = module.compiledValues.shift;
const captured = codec.params[0].capture(hostValues);
const prepared = module.prepareCompiled('shift', [[0, captured]]);
const amount = codec.params[1].capture(0.25);
const destination = new Float32Array(hostValues.length);
const count = module.callPreparedCompiledInto(prepared, [amount], destination);
```

This extends existing sealed-value preparation. Bound and changing arguments
remain module-owned typed handles; mutable original host inputs are never
retained. Binding validation, invariant guarantees and declared preconditions
follow `callPreparedCompiled`. Contracts run before destination writes.

The caller supplies sufficiently large, disjoint storage, as for `functionsInto`.
Only the first returned `count` elements are written; the tail is untouched.
This trusted destination interface has no wire/materialization resource budget.
It is synchronous and writes are not transactional: an exception from a
destination setter can leave partial output. Arbitrary setters and capacity are
not validated. Use the bounded codec interfaces for untrusted transport.

The destination uses ordinary JavaScript public values: finite float values are
Numbers, while nonfinite float values retain exact bit tags. A typed numeric
array is appropriate when its elements fit that representation. Use an ordinary
Array when preserving tagged nonfinite results or structured elements.
`compiledValues.result.materialize` keeps its existing canonical bit-tag format.

For eligible terminal scalar-list stages whose preparation retains no lexical
computation, the existing destination emitter writes directly without allocating
a result list or result handle. Unsupported terminal forms retain the ordinary
result-list fallback. Residual bodies keep their existing successful-value caches and
copy final elements. Structured elements are deeply detached, including nested
lists and tags. Mutating a destination cannot change retained inputs, cached
values or earlier returned results. There is no new memo table or retained
scratch pool. Intermediate stages and residual result lists may still allocate.

This also avoids constructing canonical float-tag records only to materialize
their numeric values at the destination. Records returned by source helpers may
still exist before detachment; public output records remain necessary. No
arithmetic, loop ordering, equality, source identity or planner authority changes.

## Small prepared calls

An ordinary unguarded implementation with zero to four arguments can
read captured values from the token and check changing handles once in
parameter order. The arguments stay local to the invocation, including
when a getter or a destination setter calls the token again. This avoids
copying the argument array, mapping it to a second array and spreading
the result. Larger arities, contracts and residual bodies keep the
general adapter.

For scalar lists, eligible terminal stages write directly to the destination.
For structured lists, the ordinary body still runs to completion before the
first write. Each element is then copied with the existing deep copier.
Rows, nested arrays and nonfinite tags still belong to the caller. There
is no new cache of inputs, outputs or destination buffers.

The reference test covers all 63 binding masks at arities zero through
five for both scalar and nested record lists. It also exercises foreign
handles, getter order, contract failures, reentrant getters and setters,
mutation, partial writes and retry. An identity function that returns its
input list directly checks the detachment boundary. Instrumenting 1,000
calls with eight records each counted 1,000 argument slices and 1,000
maps in the earlier adapter and zero of either in the revised one. This
measures those two operations only. It does not estimate total allocations.

### Record lists

A [Linux result](https://github.com/siliconjungle/ink-lang/actions/runs/50323468554/job/155232107238)
for `move-prepared-8` on Node 22 had five stable controls and three
processes over budget. The median ratio was 1.105 against the frozen
prepared-call baseline. An [earlier run](https://github.com/siliconjungle/ink-lang/actions/runs/50316358293/job/155207361884)
on another Linux CPU measured 0.960 on the same emitted JavaScript.
The regression prompted a change to shared argument handling. The
workloads, frozen baselines, sample counts and budgets remain unchanged.

On an Apple M4 Pro all 14 cases passed in each engine against the
frozen baseline and, in a separate measurement, against the
[preceding compiler](https://github.com/siliconjungle/ink-lang/tree/0f98656731376a01d308f59bceadc08265159d85).
The first two times below are from the comparison with that preceding
compiler. They are medians of five process medians in nanoseconds.
Each process used 15 calibrated samples per role. Each ratio is the median
of the five within-process ratios. Lower is faster. The control column
compares two copies of the preceding module.

| Engine | Rows | Previous ns | Revised ns | Revised / previous | Control | Revised / frozen |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Node 22.22.1 | 8 | 308.43 | 285.16 | 0.927 | 0.995 | 0.969 |
| Node 22.22.1 | 100 | 3311.66 | 3294.16 | 0.994 | 0.994 | 0.991 |
| Node 26.1.0 | 8 | 309.27 | 284.79 | 0.922 | 0.997 | 0.951 |
| Node 26.1.0 | 100 | 3465.19 | 3465.41 | 0.987 | 0.995 | 0.985 |
| Chrome 159 | 8 | 273.90 | 257.11 | 0.939 | 1.000 | 0.965 |
| Chrome 159 | 100 | 3125.00 | 3088.38 | 0.996 | 1.004 | 0.975 |

This fixture grew by 294 bytes, from 190,566 to 190,860 bytes. That is
one change per module with an eligible structured signature. The scalar
and larger copy loops still use the existing representation rules.
The largest increase among the 42 direct comparisons was
`shift-prepared-100` on Node 26 at 1.055 times the previous release.
That case measured 0.937 against the frozen baseline in its separate
run. Both passed the unchanged gate. The eight-record improvement
does not extend to every workload or machine.

For the direct comparison, build the same call-boundary source with the
preceding compiler, use that output as the temporary baseline in a private
copy of the [fixture](../bench/functionality/call-boundaries/) and set
its matching SHA-256 in the private configuration. Run the normal
[engine gate](../tools/engine-gate/) with the revised compiler.
The committed configuration always uses the frozen baseline.

### Earlier scalar-list measurement

Instrumentation of 1,000 calls on the small shift fixture counted 1,000
argument slices and 1,000 maps before and zero of either on the direct path.

On an Apple M4 Pro the unmodified call-boundary rollout measured the
following for `shift-prepared-8`. Times are medians of per-process medians
for the gate's pinned baseline and the new candidate. Each engine used five
fresh processes with 15 calibrated samples per process. Ratios use paired
samples. The A/A column compares two copies of the baseline.

| Engine | Baseline ns | Candidate ns | Paired ratio | A/A |
| --- | ---: | ---: | ---: | ---: |
| Node 22.22.1 | 79.81 | 53.96 | 0.670 | 0.998 |
| Node 26.1.0 | 79.94 | 50.57 | 0.635 | 1.000 |
| Chrome 159 | 67.14 | 42.72 | 0.632 | 1.008 |

The module for this fixture grew by 1,234 bytes relative to the prior
candidate. The measurements cover this particular workload. They grant no
rewrite authority, change no rollout threshold and imply no selection rule.

## Validation and measurements

`lowerings/js/tests/call_boundaries.rs` compares complete results against the
independent reference evaluator in native F32, captured F32, bit-carrier F32 and
binary64 modes. It covers NaN payloads, signed zero, nested output mutation,
foreign handles/tokens, changing inputs, contracts, retry, destination tails,
typed arrays, retained residual indexes and compact-adapter fallback. A separate
allocation probe checks the terminal scalar-list result array is absent. A
separate four-mode regression verifies that private copier symbols cannot rename
source field/type names containing `__ownedValue`; helper namespaces are assigned
as symbols rather than text replacements inside emitted code or schemas.

The public [complete-call corpus](../bench/functionality/call-boundaries/README.md)
measures ordinary scalar/list/record calls, reusable public destinations, prepared
destinations and capture/preparation included in the timed interval. Its source
is authored in Ink and does not depend on an application repository.
Node 22.22.1, Node 26.1.0 and real Chrome remain separate gates. Conformance is
finite validation, not a proof of emitted code or V8 correctness.
