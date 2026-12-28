# Build cache

Choose a local directory that only trusted users can write. Caching is
optional. An unset or empty `INK_BUILD_CACHE` leaves it off.

~~~sh
export INK_BUILD_CACHE="$PWD/build/ink-cache"
export INK_BUILD_CACHE_LOG=1
ink build game.ink --target javascript -o build/game.mjs
ink build game.ink --target native -o build/game
~~~

The log reports hits, misses, stores, damage and reuse after admission on
standard error. Application packages still require a fresh output directory on every run.

## Which work can be reused?

| Build | Reused work | Work performed again |
| --- | --- | --- |
| `check SOURCE.ink --json` | The successful output line | Import walk and input hashing |
| Plain `build SOURCE.ink --target javascript [--js-metadata MODE] -o OUTPUT` | JavaScript and plan file | Import walk, hashing and output publication |
| `emit-rust` and state builds targeting Rust, native or Wasm | Generated source and, for projects, the ABI and wire contracts | Admission, selection, exports, requested initial state, maps, packaging and any required Cargo invocation |
| `build-app` with a plain Ink entry | CPU emission, evaluated configuration and frame data, and generated shader source | Asset validation and hashing, shader validation, matching the frame to that shader, instance preparation, packaging and Cargo where required |
| Applications with a separate `--graphics` entry | A separate entry for each source graph | A changed file invalidates each graph that imports it |
| Rust-backed builds using the runtime toolchain | Cargo dependencies and fresh compilation units | Cargo resolves the applicable flags, dependencies, compiler and target |

The first two rows match exact command shapes. Extra options bypass whole-command
reuse. Source-map application builds and package inputs bypass the corresponding
application source lookup. The compiler always reads an external `--shader` file
again. Output bundles are assembled in a fresh staging directory even on a hit.
No executable, saved game, asset bytes, checked module or proof is restored from a
source entry. The application runtime still reads the assets for this build.

## Identity and invalidation

Entries include the SHA-256 of the running compiler and the `INK_*` environment
except for the cache controls. An executable's digest is remembered by its path,
size, modification time and inode where available. Clear the cache if replacing
a compiler in place while retaining all those attributes.

Whole-command keys cover source arguments and the path and digest of every
input, including standard modules. Application keys cover the import walk and
source hashes, entry names, CPU target, requested read loans and shared record
choices. Paths inside the working directory are relative to it, so generating
the same source tree in a new staging directory can hit. The compiler compares
the files actually loaded with that walk before storing. Settings applied
after source generation, such as the browser transfer mode, are applied again.
Standalone Rust emissions use the checked core identity, table representation
and any checked selection's input, result and package. Selection and proof
checking retain their ordinary validation.

### Plain JavaScript builds

On an exact hit, the compiler checks the raw source key and restores the
module and its plan together. On a miss, it parses and checks the edited
program. If the checked core identity, source argument, metadata encoding,
compiler and settings all match a previous build, the log reports
`reused`. Only a small reference to that verified output is stored for the
new source key. For example, some comments in imported helpers leave the
checked module unchanged. A change to a generated type name or to a reachable
function changes the checked identity and forces fresh emission.

The default encoding and explicit `--js-metadata literal` share an entry.
`--js-metadata parsed` has a separate identity. A build with a source map,
a selection, initial data or any other extra option bypasses whole-command
reuse. The compiler checks the recorded size and digest of both files before
writing either. It can decompress large pairs concurrently when multiple
cores are available. Set `INK_THREADS=1` for sequential reads.

## Cargo

`INK_COMPILED_TARGET_DIR` still takes precedence. Otherwise cached builds
share `$INK_BUILD_CACHE/cargo-v1`. The runtime holds a lock through compilation
and copying out the requested artifact. For applications it maintains the
latest generated inputs per native or Wasm workspace under that target.
Unchanged files retain their modification times after a byte comparison.
Changed files get fresh writes. Stale files do not enter the new workspace.
Published project files are independent copies. External GPU buffers stay
outside this workspace. Cargo still runs on a hit and determines freshness.

## Trust and storage

The cache is as trusted as a build directory. Length and digest checks detect
accidental corruption. They do not authenticate a writer. If a source entry is
missing, damaged or unreadable, the compiler runs the normal source generator.
A failing compiler or Cargo invocation remains a build failure.

Source entries are compressed. Individual emission entries over 256 MiB are
skipped. Storage has no automatic eviction. Remove unused entries or the
whole directory while builds are idle. The [original benchmark](../reports/build-cache-2026-12-24/README.md)
covers only the two whole-command paths.
