# GPU

Read this when you change GPU-local values, graphs or device training. The rules in the root `AGENTS.md` still apply.

GPU-local immutable list constructors evaluate elements once in order and retain
private arrays through helpers/captures. Account for WGSL vector/record alignment
in the cumulative local storage bound, separately from packed ABI lanes. Lazy list
graph stages retain branch control and input-derived capacity bounds; actual length
stays resident. Graph wrapping must preserve direct traversal work limits. Keep
device-training evidence distinct from host tape execution and from performance:
the authored coordinate-forward/Adam consumer performs actual resident iterations,
while the prepared graph and reverse tapes retain their existing CPU path. See
docs/resident-source-training.md.
