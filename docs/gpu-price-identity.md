# Physical GPU measurement identities

Runtime assembly records `gpu_implementation_sha256` by hashing the complete GPU
lowering manifest and actual WGSL sources, before adding runtime metadata. It
binds stage grouping, graph edges, layouts, resource limits and dispatch schedules.
The selected scalar/packed browser and native host/device sources are also bound
by `runtime_host_sha256`.

Whole-call scopes use `ink-complete-call-v3`; placement scopes use
`ink-pipeline-placement-v2`; prepared calls use `ink-prepared-call-v2` around the
whole-call scope. Resident session/engine scopes inherit the physical identity
through the pipeline scope. Native and browser whole-call tuple fields agree.
Missing or malformed physical identities provide no comparable adaptive scope.
Explicit backend requests and static policies remain available. Prior profiles
are not migrated: automatic alternatives need new comparable offline lifecycle
measurements. The shared ABI still owns the actual selection algorithm; runtime
performs no profitability probes.

Validation includes 12 runtime Rust tests and 125 Node tests, with no skips.
Actual scalar/packed emission records the identities. Tests change shader bytes,
graphs, dispatch dimensions, layouts and previously unknown physical fields.
An independently retained real one-node/eight-node software-float artifact pair
has equal core, CPU, JavaScript and old host identities but different new GPU
identities. Fresh default lowering reproduces the one-node artifact. Native and
browser keys agree; the independently pinned planner rejects reusing placement
prices across the pair. Ordinary and resident automatic decisions also retain CPU
when presented with prices for the other implementation.

These are measurement-isolation checks. Hashes grant no equality, rewrite,
applicability or profitable-selection authority. This change enables no automatic
GPU staging policy and establishes no game performance result. The optional
scalar-capacity API remains under validation/integration. Full game rendering,
Studio integration, portable packaging and strict whole-game performance gates
remain open. CI is verified only after every required job finishes green.
