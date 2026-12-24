# Writing Ink

Start in an existing directory with `ink new demo.palette`. This creates a
new `demo.palette` directory with a working package, tests, sample arguments
and a README. Use `ink new demo.palette -o my_folder` for a different folder.
The command uses local templates and refuses to overwrite an existing path.
Change to the new directory, then try `ink test .` and
`ink run lib.ink shade arguments.json`. The starter returns `0`.

Read this guide offline with `ink guide`. Use `ink guide constraints` to show
only matching sections.

Save **one** Ink example below as `first.test.ink`. The compiler checks these
examples in its own tests. Use the following commands on your own source.

~~~sh
ink check first.test.ink --json
ink test first.test.ink
ink targets first.test.ink
~~~

For local or AI-assisted editing, query `ink reference SEARCH` for signatures,
restrictions and syntax, then `ink examples SEARCH` for full examples.
Use `ink reference` without a query to list the built-ins, methods and available
standard modules. Its `reserved_functions` field lists names reserved by the
pure function checker. Use `ink lsp --stdio` for editor hints.

Treat source that somebody sends you as untrusted. Inspect its package in
a [restricted worker](desktop-sandbox.md) before you grant any effects.
Ordinary compiler and editor commands assume a trusted workspace.

## Module, fn and test discovery

A `module` names the file. A pure `fn` reads its arguments and returns a
typed value. Use `let` for a binding. End a statement with `;`. For example,
the offset at column 3 in row 2 of an 8-column grid is 19.

~~~ink
module Grid;
fn offset(width:u32, row:u32, column:u32)->u32 {
    let start = width * row;
    return start + column;
}
fn test_offset()->Bool {
    return offset(8, 2, 3) == 19;
}
~~~

`ink test DIRECTORY --list` finds `*.test.ink` and `*_test.ink` files.
Each `test_*` entry must be a pure function returning `Bool`, taking either no
argument or one `seed: u64`. A seeded test runs once for each seed from 0 to 7.
For a direct call, save `[8,2,3]` in `args.json`, then run
`ink run first.test.ink offset args.json`. Expected output is `19`.

## Imports and standard modules

Use `import` and an alias before the declarations. Put `std:` in front
of a standard module name, for example `std:words`. A local import might
read `import "grid.ink" as grid;`. Packages declare their external aliases
in `ink.json` and refer to them with `pkg:alias`. Qualify a call with its alias.

~~~ink
module Levels;
import "std:words" as words;

fn test_clamp()->Bool {
    return words.clamp32(27, 1, 12) == 12;
}
~~~

## Records and constructors

Give each field a name and type. Build a record with braces, access fields
with a dot and return a new record to express an update.

~~~ink
module Layout;
record Point { x:u32, y:u32, }
fn east(p:Point)->Point {
    return Point{x:p.x + 1, y:p.y};
}
fn test_east()->Bool {
    let next = east(Point{x:4, y:9});
    return next.x == 5 && next.y == 9;
}
~~~

## Enum variants and match

An `enum` names alternatives. Give a variant a payload type when it needs
data. Use the qualified variant name in expressions and cover every case
when matching.

~~~ink
module Pens;
enum Pen { Up, Down(u32), }
fn ink_used(pen:Pen)->u32 {
    return match pen { Pen.Up => 0, Pen.Down(amount) => amount, };
}
fn test_pens()->Bool {
    return ink_used(Pen.Up) == 0 && ink_used(Pen.Down(9)) == 9;
}
~~~

## Numbers, conditions and wrapping

Types include `u32`, `i32`, `u64`, `Int`, `f32` and `f64`. Fixed-width
integer arithmetic wraps. Specify a type to remove ambiguity. Use `if`
and `return` for an early exit. `choose` is a built-in function name.

~~~ink
module Bounds;
fn next(n:u32)->u32 {
    if n == 9 { return 0; }
    return n + 1;
}
fn test_wrap()->Bool {
    let last:u32 = 4294967295;
    return next(9) == 0 && last + 1 == 0;
}
~~~

## Option, Some, None and unwrap_or

Use an exhaustive `match` to supply a default inside a pure function.
The `Option.unwrap_or` method is available in actions. `Option.map`
takes a function that transforms an existing value.

~~~ink
module Defaults;
fn available(value:Option<u32>)->u32 {
    return match value { Some(n) => n, None => 0, };
}
fn test_available()->Bool {
    return available(Some(8)) == 8 && available(None) == 0;
}
~~~

## Result, Ok and Err

Use `Result<T,E>` for a successful value or an explicit error.
Cover both cases in a `match`. A pure function returning `Err` has
no effects to roll back.

~~~ink
module Sizes;
fn width(n:u32)->Result<u32,String> {
    if n == 0 { return Err("empty"); }
    return Ok(n);
}
fn test_width()->Bool {
    return match width(0) { Ok(n) => false, Err(reason) => reason == "empty", };
}
~~~

## List, map and filter

A `List<T>` is immutable. Pass a lambda with `fn(item)=>expression`.
A type annotation helps when there are no elements to infer from.

~~~ink
module Selection;
fn test_filter()->Bool {
    let input:List<u32> = [3, 1, 4];
    let kept = input.filter(fn(n)=>n > 2);
    let doubled = kept.map(fn(n)=>n * 2);
    return doubled == [6, 8];
}
~~~

## Buffer, var, for and generics

A generic function can work with different element types. Supply the type
explicitly when calling it, as in `twice<u32>(values)`. Use a local
`Buffer<T>` to grow a collection. Rebind the returned buffer on every
`push`. The `for` loop traverses a finite input. `freeze` turns the
temporary storage into an immutable result.

~~~ink
module Collect;
fn twice<T>(input:List<T>)->List<T> {
    var output:Buffer<T> = Buffer.empty();
    for item in input {
        output = output.push(item);
        output = output.push(item);
    }
    return output.freeze();
}
fn test_twice()->Bool {
    let values:List<u32> = [2, 7];
    return twice<u32>(values) == [2, 2, 7, 7];
}
~~~

## Reproducible weighted selection

Import `std:random`. A named stream separates one family of choices from
others. Each slot selects a reproducible draw. Preserve the seed, stream
name, slot, algorithm version and weight order to repeat it. A zero or
overflowing weight total yields `None`. Handle that case explicitly.

~~~ink
module Pigment;
import "std:random" as rng;

fn shade(seed:u32, cell:u32, weights:List<u32>)->Option<u32> {
    let stream = rng.stream_v1(seed, "pigments");
    return rng.weighted_v1(stream, cell, weights);
}
fn test_only_blue()->Bool {
    return shade(42, 15, [0, 0, 3]) == Some(2);
}
fn test_empty_palette()->Bool {
    return shade(42, 15, []) == None;
}
~~~

## Constraints, ranking and nested work

Keep fixed choices in your source or input. Give each proposed change an
authored key and one Boolean result per rule. A hard failure disqualifies a
proposal. A soft pass adds points. Here a mark must stay inside the page
and preferably land on an even column. Search keeps the two best valid keys.

~~~ink
module Marks;
import "std:generation" as gen;

fn mark(id:u32, x:u32, width:u32)->gen.Candidate {
    return gen.Candidate{key:id, passes:[x < width, (x & 1) == 0]};
}
fn ranked(width:u32, budget:gen.Budget)->List<u32> {
    let rules:List<gen.Constraint> = [
        gen.Constraint{id:10, hard:true, weight:0},
        gen.Constraint{id:20, hard:false, weight:3}
    ];
    let candidates = [mark(7, 1, width), mark(4, 2, width),
                      mark(1, 8, width), mark(3, 0, width)];
    let work = gen.reserve(budget, 4);
    return match gen.search(rules, candidates, work.child.remaining, 2) {
        Some(report) => report.ranked.map(fn(score)=>score.key),
        None => [],
    };
}
fn test_tie_break()->Bool {
    return ranked(5, gen.Budget{remaining:4, depth:1}) == [3, 4];
}
fn test_bounded()->Bool {
    return ranked(5, gen.Budget{remaining:2, depth:1}) == [4, 7];
}
~~~

The fourth mark wins the tie by key only when it is visited. Continue
other stages with `work.parent` to avoid spending the same allowance twice.
Inspect `report.scores` for missed rule IDs and `report.truncated` for work
left undone. Here invalid search parameters yield an empty result. Return
the `Option` directly when the caller needs to distinguish invalid parameters
from no matches. The host enforces a separate execution budget for untrusted
code, even if that code ignores the cooperative budget.

## State, query, change and event

Use `state` for a persistent value. A `query` can read it. A `change`
can update it and `emit` an event. Declare the roots and channels in
`reads`, `writes` and `emits`. These declarations describe required
effects. A host decides which permissions to grant.

~~~ink
module Inventory;
state Count:u32 = 0;
event Changed:u32;
fn add(a:u32, b:u32)->u32 { return a + b; }
query count_now()->u32 reads(Count) {
    return Count;
}
change increase(n:u32)->u32 reads(Count) writes(Count) emits(Changed) {
    Count = add(Count, n);
    emit Changed(Count);
    return Count;
}
fn test_add()->Bool { return add(2, 3) == 5; }
~~~

A host reviews the proposed state and events before committing a package
call. Keep the previous save on rejection. Deliver external effects after
acceptance and acknowledge outbox entries after delivery.

## Packages, exports and safety

A [package](packages.md) declares its source files and public exports in
`ink.json`. `ink package lock DIR` writes its dependency lock.
`ink package api DIR -o current.inki` emits a public interface.
`ink package compare old.inki current.inki` reports breaking changes.
A compatible interface can still have a different implementation digest.

For an end-to-end worked example, see [two independent authors](../examples/composition/README.md).
A [signed catalog](package-registry.md) authorizes a release. Review the
exact archive and its effects before assigning a host policy. Require
`--isolated` for a restricted native child on supported platforms.
Choose [data packs](data-packs.md) for values without package execution.

See the [standard library](standard-library.md) and [developer tools](development-tools.md)
for more examples and details of the checked reference.
