# Modules and a small standard library

The Ink distribution resolves explicit source imports before semantic checking:

```ink
module shop;
import "stock.ink" as stock;
import "std:words" as words;

change put(id: stock.ItemId, n: u32)
    -> Result<Unit, stock.Error>
    writes(stock.Items) emits(stock.changed)
{
    return stock.put(id, stock.Item { stock: words.clamp32(n, 0, 100) });
}
```

Paths are relative to the importing file. Standard modules are embedded,
versioned source modules shipped with the compiler. No network resolution or
implicit catalogue update occurs. In ordinary file-based projects, every top-level declaration is accessible
through the import namespace, including types, functions, queries, changes,
state roots, keeps and events. The root module's names remain its public host
entry points; imported implementation names are linked internally. For explicit export boundaries and version pins use [packages](packages.md).
Dynamic imports and import cycles are rejected. A `private state`
declaration is inaccessible through an import namespace.

Qualified types, record constructors and effects use the same namespace syntax
as function calls. Record fields and locally shadowed values retain their own
names. Import aliases cannot be shadowed by parameters, locals, lambdas or
module declarations. Duplicate module identities in separate files, missing
exports and cycles have explicit diagnostics. Parser errors include source
file, original line and column, even after namespace expansion. An identified
pure-function type error points to that function's original file and declaration
header, including imported helpers. Other semantic errors retain the linked
entry file and readable module names. The loader walks imports iteratively in depth-first order. It indexes
each namespace once and uses sparse byte offsets for diagnostics.

| Source budget | Development | Restricted |
| --- | ---: | ---: |
| Files, including embedded modules | 8,192 | 128 |
| Original bytes per file | 16,000,000 | 1,000,000 |
| Original bytes across all files | 256,000,000 | 4,000,000 |
| Header scanner tokens across all files | 8,000,000 | 300,000 |

The parser separately bounds each expanded source to 32 MB and two million
tokens. The checked executable has independent [structure and size limits](language-specification-draft.md).
The host can supply a smaller `modules::ModuleLimits` to `load_with_limits`
or supply a closed source view to `load_from`. Ordinary filesystem loading is
for trusted projects. Source ceilings alone do not isolate untrusted inputs.
Use `python3 tools/bench_modules.py OLD_INK NEW_INK` for fresh-process
timings and graph digests. Oversized inputs report rejection separately.

Run `ink modules SOURCE` to inspect the resolved dependency graph and content identities. The loader records each dependency's declared module, resolved path and SHA-256.
It links ordinary existing IR and then runs the same type/effect/dependency
checks and core admission. It adds no types, proof rules or optimisation catalogue.
Imported declarations use bounded deterministic names derived from their declared
module and declaration identities. Alias changes and relocating identical module files do not
change the linked program identity; changing a module declaration can change
persistent type/state identities. Schema evolution is outside the current scope.

A change can assign an imported value state directly when it declares that root
in `writes`, for example `stock.Current = next;` in a change with
`writes(stock.Current)`. The parser recognizes the explicit write root before
linking; normal checking still requires a real value state of the right type
and the declared effects. Table roots use table operations. An imported write
participates in the same transaction, keep invalidation, events and portable
checkpoint as local writes; returning `Err` rolls all of them back. Importing
the same file through two aliases shares one state declaration.

`stdlib/words.ink` contains min/max for u32/u64 and u32 clamp. Clamp evaluates
`min(max(value, low), high)`; callers should supply `low <= high` when that is
their intended interval. `stdlib/lists.ink` contains sum, integer prefix scan,
sorting for u32/u64 and count for u32 lists. Arithmetic follows Ink's wrapping
word semantics. These are ordinary checked source functions, not trusted
optimisations or an algorithm catalogue. More library modules can use the same
import mechanism.

The [documentation index](README.md) links the current standard-module families.
`std:render` describes render frames. The local graphics/application integration
also supplies `std:graphics`, `std:graphics_present` and `std:application`, plus
the ordinary numerical algorithms in `std:libm`, `std:trig` and `std:power`.
See [current development](current-development.md) for publication status and
[numerical libraries](numerical-libraries.md) for the exact API and limitations.
Standard-module availability follows the compiler's pinned/embedded source,
not whichever knowledge checkout happens to be nearby. Importing a function
does not establish GPU eligibility or admit an optimisation.

Run the example with `ink build examples/modules/main.ink -o build/shop` or
choose `--target javascript`, `rust`, `wasm32` or `webgpu`. Imported flat pure
closures remain eligible for GPU execution; imported actions execute on the
host. `tests/modules.rs` checks scope, namespace errors, imported types/state/
events and complete backend parity, including Wasm/wgpu when enabled.

## Install

After a recursive clone, `python3 tools/install.py --prefix DIRECTORY` installs a
relocatable CLI and its optional pinned planner/knowledge tool bundle. A bare
`cargo install --path . --locked --bin ink` includes the embedded standard helpers.
Use `ink doctor` for tool locations and `ink explain SOURCE` to inspect checked
types, effects, selections and checkpoint identity. Native/Wasm/GPU builds still
require their target toolchains. See [installation and inspection](installation.md)
for independent package paths, offline replay and the remaining debugging scope.
