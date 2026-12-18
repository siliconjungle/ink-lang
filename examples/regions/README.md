# Walk a generated region

Run two layers of Ink code with a restricted worker for each layer. The
host supplies a window, an authored value and an exclusion. Move away
from the authored cells and back. The script checks the whole restored
checkpoint against the original, including the cells outside the visible
window that the algorithms needed.

From the standalone compiler directory, use Python 3 and a trusted build
with the sandbox guest. In a source checkout, substitute your bundled
compiler path, such as `./target/release/ink`.

~~~sh
./bin/ink sandbox doctor
python3 -B examples/regions/walk.py --ink ./bin/ink
python3 -B examples/regions/walk.py --ink ./bin/ink --seed 17 --steps 8
~~~

## What to look for

1. The [start request](start.json) asks for twelve visible cells. The
   [fill algorithm](../packages/fill/lib.ink) uses a seeded weighted draw.
   [Mosaic](../packages/mosaic/lib.ink) scores each candidate using the
   nearby fill values. Both preserve authored rows. Layer 9 excludes the
   value zero at the cell just to the right of 77.
2. The host pauses after 21 of 31 cell evaluations. There is no partial
   grid to display. It resumes in a fresh process. With seed 42 the middle
   row reads `[1, 77, 2, 1]`.
3. The [edit](edit.json) fixes the third cell to 88. This takes four cell
   evaluations. The host could discard the change by keeping the old
   checkpoint and its independently stored digest.
4. The [second version](../packages/mosaic-pick/lib.ink) has the same
   public API and a different implementation. It rejects both old
   checkpoints. The host rebuilds from the seed and authored inputs.
5. Each one-column move shifts demand. With the defaults, `evaluations`
   reads `[7, 7, 7, 7, 28]`. The final move jumps back four columns.
   `returned` and `upgraded` should match. Only the active window and its
   dependencies need generated rows.

## Change the rules

Start with `--seed` or edit the supplied positions in a copy of the
requests. The checks in [walk.py](walk.py) describe this fixture. Update
them when changing its dimensions or rules. To change a generator,
edit a copy of its Ink source and review the new package digest and
permissions before updating its host policy.

This example uses trusted local source and temporary files. The host
controls the paths, limits, and layer connections. The example stops if
the requested isolation cannot start. To add distribution, follow
[the signed publishing example](../composition/README.md) and supply
`--trust`, `--cache` and a verified source or `--offline` when generating.
