# Differentiation

Read this when you change forward or reverse differentiation, tapes or gradients. The rules in the root `AGENTS.md` still apply.

Source forward/reverse differentiation uses the objective's F32/F64 precision,
homogeneous trainable shapes, fresh bounded owned tapes and fixed operation/
adjoint order. Preserve independent hygienic precision domains and legacy F32
source images. Neither AD mode may drop an objective/helper proof precondition;
unsupported transport rejects with a diagnostic. Preserve primal evaluation, lazy branches/defaults,
repeat_until's exclusive stop and fold_until's inclusive terminal step. Capacity
and zero-cotangent policy are explicit; never substitute reverse for forward AD
by equality or silently drop proof preconditions. Variant fold arms returning owned carriers run once; plain-valued contract
observations retain readonly captures. Consumed captures invalidate the outer owner across either arm, while repeated
and borrowed callbacks retain their restrictions. Normal helpers remain checked;
no AD transform, provenance or sampled gradient grants rewrite authority. CPU
host tape execution is distinct from actual eligible GPU dispatch. See
`docs/source-reverse-differentiation.md` and required `source_reverse` conformance.

Whole static reverse tapes use explicit compiled_reverse_gradient/linearize
requests (including piecewise forms). Preserve exact legacy F32/F64 reverse source
images when the new forms are absent. Successful static elaboration has a distinct
checked image and checkpoint/proof bindings; never relabel stored identities. Share only identical fixed operations on
evaluated immutable scalar operands; retain distinct logical node capacities,
strict unused work, descending nodes, ordered repeated edges and stopZero's lazy
gate. Scalar SSA liveness may shorten storage, never erase dead-node chain rules.
Shallow ordinary scalar continuation composition stays within existing target limits;
optional source/node/phase/live/module bounds retain the owned-tape fallback and
restore declarations/names. Omit bundled tape declarations only when no dynamic
request references them. This grants no algebraic, physical, device-training or
profitability authority. See docs/static-reverse-tapes.md and required source_reverse
complete-history conformance.
