# Installation and inspection

The compiler and sandbox can be [built without the proof store](#build-without-the-proof-store).
For the full authoring distribution, start with a recursive clone. The build
uses Git, Rust and Cargo. The installer uses Python 3.10 or newer.

```sh
git clone --recurse-submodules https://github.com/siliconjungle/ink-lang.git
cd ink-lang
python3 tools/install.py --prefix "$HOME/.local/ink-0.1"
export PATH="$HOME/.local/ink-0.1/bin:$PATH"
ink --version
ink doctor
```

## Choose the installed data

| Profile | Installed resources | Typical use |
| --- | --- | --- |
| `--profile compiler` | Executable, licenses and provenance | Run or check a program, emit a target, replay frozen selections and check supplied evidence |
| `--profile tools` | Compiler, planner, Python authoring modules and their supporting data | Search an external store selected by the host |
| `--profile full` (default) | Tools plus the pinned store and library proof archives | Self-contained authoring and research |

The standard library is embedded in the executable. The compiler profile
skips pip and installs no planner or proof database. The tools
profile omits `knowledge/store` and `knowledge/libraries/proofs`. It still carries
producer inputs and examples. Supply any specific library archives a workflow
requires separately. All profiles can use a trusted prebuilt `--binary`.
The installer streams committed Git blobs and hashes files in chunks.
It records the selected profile in the distribution manifest.

For scale, one Apple Silicon build occupied about 47 MiB for the compiler,
164 MiB for the tools profile and 2.1 GiB for the full profile. These were
local filesystem measurements using the same executable with its guest.
The full manifest contained 267,692 file hashes. Streaming the manifest
reproduced every hash with a 72 MiB peak for that step in isolation.
The Git subprocess, Python dependency installation and the compiler build
have separate memory costs. These measurements describe authoring tools.
They do not set the size of a distributed application.

~~~sh
python3 tools/install.py --profile compiler --prefix ./build/player-cli --binary ./target/release/ink
python3 tools/install.py --profile tools --prefix ./build/author-cli --binary ./target/release/ink
~~~

For a small deployment, export a selected proof on the authoring machine
and send only the checked core and its required evidence to the verifier.
The following example uses a published U32 bit law and a minimal program.

~~~sh
PYTHONPATH=knowledge python3 -m ink_knowledge --root knowledge export --sparse \
    --entries 86243c18c177a6a4ff0bcb21910b8beb4d21c77f340f730ee6e6c3a7ef246e76 \
    -o build/gate.json
echo 'module Demo; fn identity(x:u32)->u32{return x;}' > build/demo.ink
build/player-cli/bin/ink emit-core build/demo.ink -o build/demo.core.json
build/player-cli/bin/ink knowledge-check build/demo.core.json build/gate.json
~~~

The small export includes the selected objects, their dependencies and
authenticated membership paths. The compiler independently rechecks them.
The `--sparse` option bypasses the discovery index and refuses an unbounded
fallback. Use ordinary export for older layouts when this bounded walk fails.
For broad searches, `python3 -m ink_knowledge` also accepts `--index-dir PATH`
to keep the disposable index outside the canonical store. See the
[knowledge export guide](../knowledge/docs/subset-exports.md).

## Optional profile-guided compiler

Use this source build on a machine that compiles many Ink programs. It
builds the compiler twice, so a single project build may take longer overall.
The normal release command and the default installer stay unchanged.

~~~sh
rustup component add llvm-tools-preview
python3 tools/build_profiled_compiler.py --output build/profiled
build/profiled/ink check examples/hello.ink
~~~

Run these commands in a checkout with the pinned submodules. The script uses
the host target of the active Rust toolchain. If the toolchain is managed
outside rustup, pass `--llvm-profdata PATH` for the matching LLVM version.
Use `--offline` after fetching all locked dependencies. Choose an unused
output directory for each build.

The script follows [rustc's profile-guided optimization procedure](https://doc.rust-lang.org/rustc/profile-guided-optimization.html).
It builds an instrumented release, runs the bundled examples through the
JavaScript and Rust emitters with caching disabled, and merges the counters
using [llvm-profdata](https://llvm.org/docs/CommandGuide/llvm-profdata.html).
The examples exercise numeric operations, collections, graphics, state and
learning. The profile describes the compiler's execution. It contains no
gameplay measurements and grants no source optimization decision.

The second build uses the merged profile. Before publishing, the script
repeats every example and compares hashes of every generated file, including
sidecars. The directory contains the executable and a JSON receipt with
tool versions and hashes. The private scratch directory, instrumented
binary and counters are removed on success or error. The executable can
also be supplied to `tools/install.py --binary`.

Benchmark against an ordinary release on your own sources before choosing a
default. Compare uncached builds and inspect the generated files separately
from the speed of the programs they implement.

## Build paths in packaged artifacts

When building from source, `tools/install.py` uses a portable compiler profile.
Optional tools resolve relative to the installed binary or an explicit
`INK_DISTRIBUTION`. A missing installation cannot pick up tools from the
original checkout. A development `cargo build` retains that fallback.
An explicit `--binary` is copied unchanged.

The installer and [web SDK builder](web-sandbox.md) use Rust's
[path remapping](https://doc.rust-lang.org/rustc/command-line-arguments.html#--remap-path-prefix-remap-source-paths-in-output).
They preserve explicit [Cargo flag precedence](https://doc.rust-lang.org/cargo/reference/config.html#buildrustflags)
between encoded and plain environment flags. Set required distribution flags
explicitly in that environment, since they take precedence over Cargo config
files. On Unix the installer also remaps the C dependency cache with
[Clang](https://clang.llvm.org/docs/ClangCommandLineReference.html#cmdoption-clang-ffile-prefix-map)
or [GCC](https://gcc.gnu.org/onlinedocs/gcc/Preprocessor-Options.html#index-fmacro-prefix-map).
The nested guest builds in its own [Cargo workspace](https://doc.rust-lang.org/cargo/reference/workspaces.html#the-members-and-exclude-fields)
against the same core sources. This keeps an external package path out of
the guest's build identity. Run `python3 tests/test_portable_build.py` when
changing either manifest.

Two clean macOS ARM64 builds with Rust 1.90.0 and separate checkout, Cargo
cache and target directories matched byte for byte on these artifacts.
The builds used release optimization level 2, 16 codegen units and no LTO.
Both generated applications used the same compiler.

| Artifact | Bytes | SHA-256 prefix |
| --- | ---: | --- |
| Compiler guest | 7,768,279 | `1f4291da95b6e480` |
| Web sandbox | 10,649,824 | `6cfcb5e372e37a68` |
| Data reader | 851,008 | `f3fbd290f6d06afa` |
| Estuary Wasm with JSON input | 1,000,821 | `4a0e45dbbda34b03` |
| Estuary Wasm with word input | 1,014,091 | `663533382fefaa1d` |
| Estuary native executable | 7,518,384 | `26a8e08c8a319edc` |

These are observations for specific builds. Use full independently trusted
digests when verifying a release. The same Rust release running on Linux ARM64
produced different Wasm bytes. Inspect native debug files, source maps,
project sources, logs and user data separately before sharing them. Build
path remapping leaves authored string literals and explicit diagnostics intact.

## Build without the proof store

Use a fresh directory and a Git server that supports partial clones. The compiler
embeds standard Ink modules from the pinned knowledge repository. A sparse
checkout of that repository supplies the modules and their license notices.
Include its root `.gitignore` so Git can check the working tree offline.
Git 2.43 can otherwise try to fetch that file during installation.
This checkout also omits the distribution's benchmark inputs and historical reports.

~~~sh
git clone --depth=1 --filter=blob:none --sparse https://github.com/siliconjungle/ink-lang.git ink-compiler
cd ink-compiler
git sparse-checkout set --no-cone '/*' '!/reports/' '!/bench/'
git submodule update --init --depth=1 -- abi native-support planner runtime lowerings
git submodule init knowledge
git clone --depth=1 --filter=blob:none --no-checkout "$(git config submodule.knowledge.url)" knowledge
pin=$(git rev-parse HEAD:knowledge)
git -C knowledge fetch --depth=1 origin "$pin"
git -C knowledge sparse-checkout set --no-cone '/.gitignore' '/LICENSE' '/libraries/LIBM-NOTICE.md' '/libraries/*.ink'
git -C knowledge checkout --detach "$pin"
~~~

The knowledge revision comes from the distribution's Git tree. When updating
the distribution, refresh the submodule pins and repeat the knowledge fetch and
checkout steps with the new pin. For the full test suite, proof authoring or
discovery against a local database, use the full checkout above.

### Choose sandbox support

The installation profile selects data files. Choose the compiler guest
separately. This works with a recursive checkout or the sparse checkout above.

| Building with `tools/install.py` | Result |
| --- | --- |
| Default | Build the guest if Rust has the Wasm standard library. Without that target, the CLI can still run trusted local programs and verify supplied proofs. |
| `--bundled-sandbox` | Require the guest. Installation fails if the build cannot include it. Use this for a host that accepts third-party packages. |
| Both [trusted guest settings](sandbox.md#share-a-trusted-compiler-across-release-targets) | Require the pinned guest. The build checks its bytes and compiler source identity. |
| `INK_SKIP_SANDBOX_BUILD=1` | Omit the guest for local development. Unset this variable before requiring or pinning a guest. |
| `--binary PATH` | Copy an existing executable with its existing capabilities. Build flags and guest pins cannot change it. |

To require the guest, install the Wasm standard library and fetch the locked
Rust dependencies. The subsequent build and packaging can run offline.

~~~sh
rustup target add wasm32-unknown-unknown
cargo fetch --locked
cargo fetch --locked --manifest-path sandbox/guest/Cargo.toml --target wasm32-unknown-unknown
CARGO_NET_OFFLINE=true GIT_NO_LAZY_FETCH=1 python3 tools/install.py \
    --profile compiler --bundled-sandbox --prefix ./build/compiler
build/compiler/bin/ink sandbox status
~~~

Check for `"available": true` in the status output. A compiler without a
guest refuses sandbox execution. Never fall back to running unknown source
with the ordinary CLI. Before accepting untrusted input, also run
`build/compiler/bin/ink sandbox doctor` in the deployed host environment.
The guest and the [native isolation layer](desktop-sandbox.md) are separate
requirements. A terminal check cannot establish that an application with
different process restrictions can start its workers.

On a host with both capabilities, you can exercise
[local publication, cold restore and revocation](../examples/composition/README.md)
without downloading a proof database.

~~~sh
python3 -B examples/composition/publish.py --ink build/compiler/bin/ink
~~~

On an Apple Silicon machine the filtered checkout occupied about 156 MiB
including Git metadata, before Cargo dependencies and build outputs. A full
developer checkout on the same machine used about 7 GiB. With lazy Git fetches
disabled, the compiler built and installed, verified a supplied proof and replayed
a sandbox recording. The source checkout and installed CLI contained no proof
store, library proof archive directory or SQLite discovery index.

## Full installation

The installer builds the CLI with `cargo install --locked` and packages committed
bytes from the pinned planner and knowledge checkouts, including the canonical
store, producer directory and planner entry scripts. New pinned producer modules
and candidate tools are packaged without a per-producer installer list.
`--cargo PATH` selects Cargo. `--binary PATH`
packages an already-built compiler instead. The installation contains `bin/ink`
and `share/ink`; move the complete directory to relocate it. It uses a fresh,
dedicated prefix and publishes it only after assembly succeeds. To upgrade,
install into another fresh prefix, validate it, then switch PATH. Existing
installations are not overwritten. Remove the dedicated prefix to uninstall.

`share/ink/distribution.json` records package revisions, file hashes, binary hash
and whether the source checkout had local edits. These describe packaging, not
proof validity. Generated native/Wasm projects still use their separately pinned
primitive/runtime dependencies and target toolchains; those are not vendored by
this installer. GPU availability depends on the application's host and device.

## Optional tools and independent packages

`cargo install --path . --locked --bin ink` remains sufficient for a bare CLI.
Its standard modules are embedded. Reference execution, literal emission and
frozen selection replay do not need an installed planner or knowledge store.

Optional tools resolve in this order:

1. An explicit `--search-tool PATH`.
2. `INK_DISTRIBUTION`, pointing to a directory with `planner/` and `knowledge/`.
3. `share/ink` beside the installed `bin` directory.
4. The original compiler checkout, for development when no bundle exists.

An explicitly chosen or installed bundle with missing resources produces a
diagnostic; it does not silently mix resources from the original checkout.
`--python PATH` chooses the interpreter for search and view proofs.

The planner and database can also live separately:

```sh
INK_KNOWLEDGE_ROOT=/path/to/knowledge-python-package \
ink build program.ink --target javascript -o program.mjs \
  --search-tool /path/to/planner/plan.py \
  --python /path/to/python3 \
  --optimise /path/to/database/store/snapshot.json
```

`INK_KNOWLEDGE_ROOT` locates the Python package directory containing
`ink_knowledge/`; the `--optimise` path selects the canonical database independently.
Installed Python packages can instead supply that import. SQLite is a disposable
local index, rebuilt when absent; a cache for another snapshot must be rebuilt
explicitly. The planner proposes bounded evidence and the compiler checks it.
Paths and packaging hashes confer no admission authority.

## Inspect a program and its checked plan

```sh
ink modules program.ink
ink explain program.ink
ink explain program.ink --selection selection.json
ink explain program.ink --optimise knowledge/store/snapshot.json
```

`modules` reports source dependencies and content identities. `explain` reports
input/selected core identities, signatures and effects, eligible and unavailable
expression regions, checked law applications and proof dependencies, and logical
checkpoint identity. It validates a selection before printing it. The source
form and `--core` form use the same checks. Search is optional; replay needs no
Python, planner, current database or network.

`doctor` reports tool versions, resource locations and missing dependencies as
JSON. It is an inspection command, so missing optional tools do not fail it.
It does not compile a target, probe a GPU or establish proof conditions.

For deeper inspection, `emit-core`, `emit-actions`, `emit-effects` and
`emit-semantic` export checked representations; build plans retain selection
packages for offline replay. These are inspectable debugging surfaces. Source
breakpoints and an interactive step debugger are not implemented. The compiler,
source/primitive correspondence, target emission and host adapters remain trusted.
