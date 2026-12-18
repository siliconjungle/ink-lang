# Offline Ink packages

A package is a versioned source tree. The compiler checks each entry against its
own dependency closure before linking a client. An archive carries all source and
pins. It has no install script, binary plugin, implicit file glob, URL or network
resolver. Treat source as visible to the recipient. Export visibility governs
imports and package entry points. It does not conceal implementation text.

## Try two packages

Run from a recursive distribution checkout with the built Ink CLI on PATH.
Use a fresh registry directory for the first publish.

~~~sh
ink package lock examples/packages/counter
ink package publish examples/packages/counter --registry build/registry
ink package lock examples/packages/summary --registry build/registry
ink package pack examples/packages/summary --registry build/registry -o build/summary.inkpkg
ink package api build/summary.inkpkg -o build/summary.inki
ink package check build/summary.inkpkg
printf '[115]\n' > build/arguments.json
ink run build/summary.inkpkg preview build/arguments.json
~~~

The result is a record with value 100. Move the archive anywhere and repeat the
last two commands. The registry is only needed during workspace resolution.
Ordinary trusted compiler commands also accept a locked local ink.json with a
sibling vendor directory or an .inkpkg archive. Run untrusted community content
through [the restricted host](sandbox.md), never an ordinary build or a system compiler.

## Manifest format 1

~~~json
{
  "format": 1,
  "name": "sample.summary",
  "version": "1.0.0",
  "entry": "entry.ink",
  "files": ["entry.ink"],
  "exports": ["preview", "apply"],
  "dependencies": {
    "counter": {"name": "sample.counter", "version": "^1.0"}
  }
}
~~~

~~~ink
module Summary;
import "pkg:counter" as count;
fn preview(n:u32)->count.Count { return count.Count{value:count.clamp(n)}; }
change apply(n:u32)->count.Count reads(count.Current) writes(count.Current) emits(count.changed) {
    return count.add(n);
}
~~~

* Package names are lowercase dotted identifiers. Versions use SemVer without
  build metadata. Requirements use Cargo's SemVer ranges. Use =1.2.3 for an
  exact requirement. A plain 1.2.3 allows compatible upgrades on explicit lock.
* List each .ink source once. A relative import stays inside the current
  package. Absolute paths, parent traversal, symlinked source files and
  undeclared paths fail. An import of pkg:alias resolves the entry of that
  direct dependency only. Standard sources are compiler-embedded.
* Only named concrete declarations in the entry can be public. Records, IDs,
  payload-free enums, events, state, keeps, pure functions, queries and changes
  carry checked signatures. A public signature cannot refer to a private type.
  Generic templates require a concrete exported wrapper. Hidden state effects
  are reported as @internal. Generated symbol spellings are reserved.
* In the optional schemas object, assign a public record, event, state, enum
  or ID a role and a positive version. For instance Count in
  [the producer manifest](../examples/packages/counter/ink.json) is a component.
  A public ID such as ink:sample.counter/v1/Count uses the package, major
  version and local key. An explicit stable key can survive a source rename.
  A role is descriptive metadata. It grants no host permissions.

## Resolution and compatibility

The registry layout is NAME/VERSION/ink.json plus declared source files.
The default registry is vendor within the workspace. The resolver selects one
version per package name, tries highest candidates first in deterministic name
order and backtracks on conflicts. It bounds resolution work, graph depth and
package count. Only the lock command updates ink.lock. Locked reads recheck the
direct requirements, transitive closure, versions and SHA-256 over each dependency's
canonical manifest and exact source strings. Changes to the root implementation
do not force a dependency relock. The whole archive has its own content digest.
Publishing creates a new version atomically in the local registry. Existing
versions are immutable through this command.

The .inki description binds the public signatures, stable identities, checked
action effects and dependency API digests. A separate source digest tracks
implementation changes. Compare two files with
~~~sh
ink package compare previous.inki proposed.inki
~~~
The command emits a JSON diff and exits unsuccessfully on breaking changes.
Additive exports are allowed. Changed dependency interfaces conservatively
require review. This is a structural compatibility check. It makes no claim of
behavioral equivalence. Linking still checks the source and emits a complete
checked program. The interface alone cannot authorize executable code.

An editor can also use independently compiled .inki files to
[check a set of packages together](composition.md#review-a-plan-without-source).
This checks the public call graph before any implementation is available.
The reviewed plan carries an optional public contract digest. The sandbox
recomputes it from the installed archives before execution.

The lock provides reproducibility relative to known pins. An attacker can
replace both an archive and its included pins. Verify the whole archive against
a trusted external digest or an authenticated catalog before granting it rights.
For portable signing, hosted catalogs, mirrors and revocation, use the
[package registry](package-registry.md). The offline workspace publisher
retains its original behavior.
