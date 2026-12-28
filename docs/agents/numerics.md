# Numerics

Read this when you change F32 or binary64 arithmetic, conversion, rounding or text primitives. The rules in the root `AGENTS.md` still apply.

Executable core V11 adds fixed F32 sqrt/division, explicit conversion, classification,
named rounding, fixed-width counts and UTF-8 byte operations. Preserve exact
rounding, canonical arithmetic NaNs, raw reinterpretation and fallible boundaries.
Derived math/text algorithms and bounded approximations remain knowledge source;
never substitute them for exact computation without ordinary equality authority.
GPU numeric operations use integer lanes; host fallback is not device coverage.
See docs/numeric-text-primitives.md and its required cross-target suites.

Binary64 uses explicit suffixed literals, raw u64 storage/transport and V15 core
meaning (V4 action trees). Keep scalar IEEE equality separate from structural
stored-bit identity. Reference square root uses independent integer significands;
CPU targets use literal binary64 arithmetic. Generated JavaScript holds every F64
and native F32 value in a plain Number, NaN included. A NaN there has no payload or
sign: it reads back as the canonical quiet NaN, also after negation or a bit
round trip. Do not add per-operation carrier checks to preserve one; tests compare
the reference after the same collapse (`tests/fixtures/nan.rs` in the lowering).
Validate bounded decimal bit strings before BigInt conversion, including changing
host getters. GPU binary64 work retains compiled CPU fallback. No F32/word law,
NaN reflexivity, precision narrowing or physical layout gains authority from the
new type. Semantic F64 proof terms currently fail closed, including closed nested
subterms. Source forward/reverse AD supports F32/F64 in the objective's precision;
neural/Adam library interfaces retain their separate F32 domain.
Keep that scope distinct from general whole-application differentiation and the
remaining Pretext/Handwired performance requirements. See docs/binary64.md.
