# Build cache

`ink build` and `ink check` start from nothing on every run. A project that
builds hundreds of separate programs, or rebuilds one large program that has
not changed, repeats work whose result is already known. The build cache
returns that stored result.

It is off by default. Set a directory to turn it on:

~~~sh
export INK_BUILD_CACHE=$PWD/build/ink-cache
ink build game.ink --target javascript -o build/game.mjs   # compiles and stores
ink build game.ink --target javascript -o build/game.mjs   # restores
~~~

Set `INK_BUILD_CACHE_LOG=1` to see each decision (`hit`, `miss`, `stored`,
`damaged`) on standard error.

## What is cached

Exactly two command lines:

| Command | Stored result |
| --- | --- |
| `ink check SOURCE.ink --json` | The line printed on success |
| `ink build SOURCE.ink --target javascript -o OUTPUT` | `OUTPUT` and `OUTPUT.plan.json` |

Any other command, target, option or source kind (a package manifest or
archive, `--core`, `--optimise`, `--selection`, `--source-map` and so on) runs
as it always has and neither reads nor writes the cache. Failures are never
stored.

## When a stored result is used

A request is identified by all of:

* the SHA-256 of the running `ink` executable;
* the command shape and the source argument as written;
* the path and SHA-256 of every file the load reads, found by the loader's own
  import walk, including embedded standard modules;
* every `INK_*` environment variable other than the cache's own.

Change any byte of any imported file, or the compiler, and the request is a
different one. The output path is not part of the identity, so the same
program can be restored to another location. Paths are, so two checkouts do
not share entries.

The executable's digest is remembered against its path, length, modification
time and inode so that it is not rehashed on every command. A compiler
replaced in place without changing any of those is not noticed; delete the
cache directory if you do that.

## Trust

The cache directory is trusted exactly as the output directory is. Anyone who
can write it can already replace the generated program. Entries are checked
against their recorded lengths and digests before use, which detects damage
and truncation, not a deliberate edit. A damaged entry is removed and rebuilt.

A stored result is the output of an earlier run of the same compiler on the
same bytes. It carries no proof, selection, equality or profitability
authority, and no other command reads it. Commands that replay proofs or
select implementations are outside the cached shapes and still do all of
their own checking.

## Granularity and limits

One entry is one whole program. That suits a project made of many independent
programs: editing one source rebuilds only the programs that import it. It
does nothing for a single large program after an edit, and an edit to a module
that every program imports rebuilds every program. Reuse inside one program
needs incremental checking and lowering, which this does not provide.

Entries are deflated. There is no eviction: delete the directory, or any part
of it, at any time. See the [measurements](../reports/build-cache-2026-12-24/README.md).
