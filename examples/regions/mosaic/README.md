# Mosaic

Edit two Ink algorithms in a single offline browser page. The first samples a
weighted palette. The second scores the choices against adjacent tiles and a
hard exclusion. The browser draws the returned words as motifs. A pin can even
supply a tile outside the four generated colors.

## Build a local page

Use a trusted checkout, Rust with the Wasm target, Python 3.10 or later and
Node. Run these commands from the repository root. Use fresh output names.

~~~sh
rustup target add wasm32-unknown-unknown
cargo build --locked --release --features bundled-sandbox
python3 tools/build_web_sandbox.py build/worker
python3 examples/regions/mosaic/build.py build/Mosaic.html \
  --ink target/release/ink --sdk build/worker
~~~

The [CLI and SDK must contain the same compiler guest](../../../docs/installation.md).
To bind both builds to a previously verified release image, supply the same
build inputs to both as described there. The builder packages Fill and both
versions of Mosaic and checks each against its pinned host policy. It
embeds the executable SDK as a dedicated worker and hashes the inline module
for the page's content security policy. The worker checks the Wasm digest and
imports before accepting a request. The page requires no server or network.

For development without a release notice inventory the builder includes Ink's
license and the math library notice. Supply the corresponding distribution
notices with `--notices DIRECTORY` before sharing a build. The directory
contains `LIBM-NOTICE.md`, `dependencies.txt`, `crates.json` and
`rust-library.html`. A matching prebuilt kit can instead supply all the
inputs with `python3 examples/regions/mosaic/build.py OUTPUT.html --kit DIRECTORY`.

## Try the example

1. Open the file in a current browser with workers, Web Crypto, Wasm and gzip
   decompression. Change **Weighted fill** to **Constrained** to see how the
   second stage changes the first.
2. Choose pine and pin the tile at (2, 1). Watch the number of evaluated
   cells drop from 157 to 4. Exclude pine there and undo the change. Move
   right one column and 15 new cells are needed.
3. Use **Step 12** to run a new request in batches. Pause or discard it.
   The previous field stays visible until the new one passes validation.
4. Choose **Edit source**, then **Fill**. Replace `[50,30,15,5]` with
   `[5,10,15,70]`. Choose **Check & run** to favor pine. Try removing the
   authored return in **Mosaic**. A rule that overwrites the sunburst fails
   the host check. Restore the example to return to the original code.
5. In **Mosaic**, switch between **Best match · 1.1** and **Full ranking ·
   1.0**. Both examples pick the same tiles. The first keeps only the
   winner. The second uses the standard constraint search. Each has its
   own draft. **Open .ink** reads a local UTF-8 source file of up to 32 KiB
   into the selected draft. Review it before choosing **Check & run**.
   A successful code change rebuilds the field from the current seed, pins
   and exclusions and clears tile undo history.
6. Choose **Export** and **Project .zip**. The archive contains the last
   accepted sources, manifests, locks, two local packages, policies, a full
   plan, the field checkpoint and a receipt. The included README shows how
   to rebuild the field with the CLI. An edit receipt and a fresh receipt
   can differ in work counts and change flags. Both yield the same field.
   To keep two releases, export each separately. The archive includes the
   running version and omits unaccepted drafts.

## Trust boundary

Use this offline example for your own drafts. It grants only the pure
`generate` entry in explicit local mode. Source strings enter the metered
compiler as data. The example tests changes in a separate worker, then checks
each row, key, palette value, pin and exclusion for the whole requested
region. A later edit can reveal a new error, so every result is checked.
The files contain no signing authority. Keep a trusted checkpoint digest
separately before accepting a future resume.

For other people's work, keep the page, SDK, policies and storage under host
control. Distribute the Ink archive via a [signed catalog](../../../docs/package-registry.md)
and use a [verified worker session](../../../docs/web-sandbox.md#signed-sessions).
Never run a supplied HTML page, unpack an unknown project into a development
checkout, adopt its policy or treat a signature as a grant.

## Check an offline build

The test uses the repository's Playwright dependency and locally installed
browser engines. Install dependencies with `npm ci --prefix bench/gpu`.
Point `INK_CHROME` at a local Chromium executable if necessary. Repeat
`--browser` to compare multiple installed engines.

~~~sh
python3 examples/regions/mosaic/verify.py build/Mosaic.html \
  --ink target/release/ink --isolated --browser chromium
~~~

The test keeps networking offline, rejects source and output errors, checks
cancel and resume, and exports five projects. It repacks the sources and
regenerates the field bytes using two workers per stage. Run it only on the
locally built, trusted example. Browser-created unsigned projects are test
inputs here. Community releases require independent admission.

Exercise a larger region without a browser using Node with the same SDK.
Each invocation goes 128 columns out and back. For the default sources the
`outputs` hashes agree and the version-bound `history` hashes differ.

~~~sh
node examples/regions/mosaic/walk.mjs target/release/ink build/worker pick 128 --isolated
node examples/regions/mosaic/walk.mjs target/release/ink build/worker ranking 128 --isolated
~~~

The script compares each patch against a separate calculation, including
evictions, pauses, an interrupted worker and signed coordinate limits. With
`--isolated` it also compares six checkpoints with independent native builds.
See [upgrading generators](../../../docs/generation.md#upgrade-a-generator).
