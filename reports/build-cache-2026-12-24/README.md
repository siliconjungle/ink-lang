# Build cache: whole-program results across separate commands

24 December 2026. One shared two-core host; see [limits](#limits).

## Question

`ink dev` and the language server already reuse checked bodies inside one
process. Separate `ink build` commands keep nothing. How much of a real
project's rebuild time is work whose result is already known, and does a
content-addressed store of whole results recover it without changing any
output?

## Workload

A private application's Ink sources at one revision, copied to a scratch
directory: 2,441 files, 403,081 lines, 19.4 MB.

* **Rule programs.** 657 separate entry files, each built with
  `ink build ENTRY --target javascript -o OUT`. A typical program imports four
  to eight modules and emits about 1.4 MB of JavaScript and a 1 MB plan. Two
  modules are imported by most programs; otherwise they share little.
* **Main program.** One entry with 119 modules (915 KB, 19,356 lines) that
  emits 20.8 MB of JavaScript and a 20.8 MB plan.

## Result

Compiler built from this change. One pass per row over the same tree; every
row's outputs were compared, file by file, with an uncached build of the same
tree.

| Rule programs, all 657 | Time, s | Restored | Outputs equal to uncached |
| --- | ---: | ---: | --- |
| Cache off | 117.1 | – | reference |
| Cache on, empty | 124.5 | 0 | yes |
| Cache on, nothing changed | 6.3 | 657 | yes |
| Cache on, one imported module edited | 7.5 | 656 | yes |

| Main program | Cache off, s | Cache on and unchanged, s |
| --- | ---: | ---: |
| `build --target javascript` | 8.01 | 0.14 |
| `check --json` | 1.10 | 0.02 |

A first build with the cache on takes 8.29 s for the main program.

## Adverse results and costs

* Filling the cache costs 6% on the rule programs and 3.5% on the main
  program.
* An edit to one of the two widely imported modules restores only 69 of 657
  programs, so that rebuild takes as long as an uncached one (118.8 s,
  measured with the uncompressed prototype below).
* Nothing is gained for one large program after any edit.
* One generation of rule results occupies 248 MB. Each edit to a widely
  imported module adds most of another generation, and nothing is evicted.
* A new dependency, `flate2` with its pure Rust backend.

## Rejected variant

Storing results uncompressed restored the 657 programs in 4.0 s instead of
6.3 s but occupied 1.4 GB per generation, and 2.9 GB after one shared-module
edit. Generated JavaScript deflates about 5× and plans about 11×.

## Validation

* `tests/development.rs` builds the same program with the cache off, empty
  and warm, at a second output path, after an import edit, after a revert,
  with a changed `INK_*` setting and with a different source spelling, and
  compares every output with an uncached build. It also truncates a stored
  result, flips a byte in one and replaces a manifest, and checks that each is
  rebuilt; and it checks that failures and uncached command shapes leave the
  cache untouched.
* The key is computed again after a successful command. A result whose
  sources changed while it was being built is not stored.

## Limits

* One two-core shared virtual machine (Linux 6.18, glibc 2.39, rustc 1.97.0),
  one pass per row, no repetition. The differences reported are far larger
  than the roughly 1% run-to-run variation seen on this host.
* Measured on distribution `043e124f` plus this change. `main` moved to
  `19d068f6`, with a newer JavaScript lowering pin, before this was merged;
  the tests were rerun there, the timings were not.
* One project. Programs that share more of their imports gain less from
  whole-program entries.
* The executable is identified through a remembered digest keyed by file
  metadata; see [the documentation](../../docs/build-cache.md).
* No macOS or Windows measurement.
