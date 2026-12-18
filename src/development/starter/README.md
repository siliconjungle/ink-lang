# Try your Ink package

`lib.ink` exports one pure function. `shade` chooses a color index using a
seed, a cell number and integer weights. It returns index zero as a fallback.
No package code runs on installation.

## Edit and test locally

Run these commands from this directory for your own trusted source.

~~~sh
ink test .
ink run lib.ink shade arguments.json
ink guide match
ink reference weighted_v1
~~~

The initial call prints `0`. Change the weights in `arguments.json` to
`[0, 0, 3]` and the result becomes `2`. Try adding your own test in
`palette.test.ink`. Run `ink check lib.ink --json` for locations and
`ink targets lib.ink` for backend diagnostics.

## Share a version

`ink.json` lists the files and exports that ship. `ink.lock` pins the dependency
graph. If you add dependencies, refresh it with `ink package lock .`.
Build a public interface and a self-contained archive locally.

~~~sh
ink package api . -o first.inki
ink package pack . -o first.inkpkg
ink sandbox inspect first.inkpkg --isolated
~~~

The archive contains the library source. Tests and sample arguments stay
local. Choose your own way to distribute it. Before an upgrade, change the
version in `ink.json`, make a new interface with `ink package api . -o next.inki`
and run `ink package compare first.inki next.inki`. The same interface can
produce different colors, so keep regression tests for important seeds.

## Accept an extension as a host

Use a compiler that includes the sandbox guest. Check the native worker
with `ink sandbox doctor`. The isolated commands fail if the required
protection is unavailable. Do not use ordinary development commands on
downloads. Independently verify the publisher and review the exact archive,
entries and requested effects before creating a policy.

For this local example, after review, put the inspected `report.package_sha256`
in place of the placeholder in a separate host file named `policy.json`.

~~~json
{"package_sha256":"REVIEWED_DIGEST","entries":{"shade":{}}}
~~~

`calls.json` contains one example request. The host grants just the named
function and no state or event effects. Run it and compare a replay.

~~~sh
ink sandbox run first.inkpkg policy.json calls.json --isolated --record first.trace.json
ink sandbox replay first.inkpkg policy.json first.trace.json --isolated
~~~

Review every changed archive before replacing the pin. A publisher cannot
authorize its own permissions on a player's machine.
