# Authored numerical libraries

These modules belong to the [local graphics/application integration](current-development.md).
They are not yet a published knowledge/distribution package release. The API
requires that development compiler and its embedded source; an older main binary
does not gain it by placing a newer knowledge checkout nearby.

## API

These are ordinary Ink algorithms with explicit input/output types.

| Import | Function | Meaning |
| --- | --- | --- |
| `std:libm` | `scalbnf(x:f32,n:i32)->f32` | Binary32 scaling by an integer power of two |
| `std:libm` | `scalbn(x:f64,n:i32)->f64` | Binary64 exponent scaling |
| `std:libm` | `expf(x:f32)->f32` | Explicit binary32 exponential algorithm |
| `std:libm` | `exp(x:f64)->f64` | Explicit binary64 exponential algorithm |
| `std:libm` | `expf_wide(x:f32)->f32` | Binary64 exponential followed by F32 narrowing |
| `std:libm` | `hypotf(x:f32,y:f32)->f32` | Scaled hypotenuse with binary64 squared-sum intermediates |
| `std:trig` | `sinf(x:f32)->f32` | Sine, radians |
| `std:trig` | `cosf(x:f32)->f32` | Cosine, radians |
| `std:trig` | `tanf(x:f32)->f32` | Tangent, radians |
| `std:trig` | `sincosf(x:f32)->Vec2<f32>` | Sine in `.x`, cosine in `.y` |
| `std:power` | `powf(x:f32,y:f32)->f32` | Binary32 power, including signed/special-value branches |

```ink
module example.numerical_libraries;
import "std:libm" as libm;
import "std:trig" as trig;
import "std:power" as power;

fn response(angle:f32, age:f32)->Vec3<f32> {
    let pair=trig.sincosf(angle);
    return vec3(pair.x, pair.y, libm.expf(-7.0*age));
}

fn weight(value:f32)->f32 {
    return power.powf(value, 1.6);
}
```

`std:math` remains separate. Its `sin_approx`, `cos_approx`, `exp_approx` and
`log_approx` return `Option` and reject inputs outside their stated domains.
Importing another module does not replace them or authorize changing existing
arithmetic or host math calls.

## Numerical and target contract

Calling a function selects its authored floating-point operation sequence.
CPU primitives provide separate round-to-nearest, ties-to-even operations,
gradual underflow and existing NaN rules: arithmetic/conversion canonicalizes
NaNs, while direct returns can preserve input payloads. Exception flags and errno
are not observable state. Reassociation, fused multiply/add, reduced precision
and native-intrinsic substitution need separate admission.

The scaling, exponential, hypotenuse, power and trigonometric kernels derive from
pure Rust libm 0.2.16 with default features disabled, commit
`dfd2203a4d6110820ad7bb65cafe1bf331a03a3d` in
[rust-lang/compiler-builtins](https://github.com/rust-lang/compiler-builtins/tree/dfd2203a4d6110820ad7bb65cafe1bf331a03a3d/libm).
The trigonometric large-input reducer is separate authored integer arithmetic
with 384 reciprocal bits and bounded binary reduction. It covers the F32 input
representation without claiming the upstream reduction sequence or a universal
accuracy proof. Upstream error analysis is not an Ink proof. Notices remain in
`knowledge/libraries/LIBM-NOTICE.md` and each module.

Reference, Rust, JavaScript and Wasm CPU implementations execute these routines.
Binary64 and exact integer intermediates are not silently narrowed for a device.
A generic GPU bundle may build with a CPU fallback reason; `gpu-required` rejects
unavailable GPU execution. Successful bundle generation and CPU outputs are not
GPU coverage. This domain differs from native numerical contracts inside a
[graphics region](graphics-source.md).

## Validation and remaining compatibility

| Corpus | Cases | Independent comparison |
| --- | ---: | --- |
| Scaling/exponentials/hypotenuse | 8,818 | Pinned libm and all four CPU implementations |
| Trigonometry | 10,260 | Same, including large inputs and reduction boundaries |
| Power | 19,710 | Same, including camera `x^1.6` inputs and special branches |

All 38,788 cases agree exactly across the four CPU implementations, including
complete query outcomes and final fixture checkpoints. These finite corpora
include exceptional values; they are not universal accuracy proofs or complete
game histories. A separate generic host check verifies ten exact CPU/JavaScript
outputs and required-GPU rejection.

Native platform results are retained separately and differ in some cases.
Even `expf_wide` differs from native F32 exponential in four selected cases.
The algorithms therefore have not replaced Rigamaroll's camera maths. Full
camera/frame, state/save, scene and strict performance acceptance remain open.
No speed, approximation or optimisation authority follows from these tests.

Selected local receipts in the sibling graphics workspace are
`proofs/libm-verified.json`, `proofs/trig-verified.json`,
`proofs/power-verified.json`, `proofs/trig-cpu-fallback-verified.json` and
`proofs/camera-numerics-verified.json`. Bindings retain source, locked independent
oracles, complete inputs/outcomes, native differences and reproduction inputs.
These local receipts are not a published release.
