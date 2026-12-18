# Signed transfers

Move a connected set of records into an existing save. Try the same operation
with and without running Ink. The page runs locally in a browser with Web
Crypto, Wasm, workers and gzip decompression. It contacts no server.

## Try it

1. Start at `item-0`. The 32 counters and one tag form a cycle. The separate
   counter has no links. One local record already exists in the destination.
2. Set the budget to 31. Preflight blocks the 32-step upgrade. Restore 32
   and select **Review transfer**. Inspect a counter, then the tag. Only the
   counter changes shape. The tag survives without a local implementation.
3. Select **Approve transfer** and download the document and receipt. The
   complete document should match [the Rust reference](reference.json),
   including the local record. The receipt identifies both publishers.
4. Reset and try **Revoke data publisher** during review. A second worker
   advances the shared checkpoint. The first worker refuses the stale
   proposal and the original save remains available.
5. Reset and choose **Keep v1**. A separate data reader checks the pack and
   copies the selected records without loading the compiler into that worker.
   Choose the separate counter to bring in just one record.

This is a local trial. Reset discards its temporary checkpoint. A deployed
host must retain trusted checkpoints across visits, bind reviews to the
previous save and commit the approved bytes transactionally. The signed
catalog here expires 365 days after building. Rebuild with fresh test keys
after expiry. The builder discards the temporary signing keys and embeds only
the fixture's public material. Do not use its trust roots in a real host.

## Build the page

Run from a trusted Ink checkout with Python 3.10+, Node 22+ and Rust.
Use fresh output paths. Both workers and the trusted CLI must use compatible
releases. The builder checks for exactly one copy of the CLI's compiler
guest in the executable worker and none in the reader.

~~~sh
rustup target add wasm32-unknown-unknown
cargo build --locked --release --features bundled-sandbox
python3 tools/build_web_sandbox.py build/sdk/executable
python3 tools/build_web_sandbox.py --data-only build/sdk/data
python3 -B examples/transfers/build.py build/Transfers.html \
  --ink target/release/ink --sdk build/sdk
~~~

Supply matching distribution notices with `--notices DIRECTORY` before sharing
a build. When using the prebuilt web SDK, run from its extracted `Ink-web`
directory with an adjacent, compatible CLI. The builder finds the included
notices automatically.

~~~sh
python3 -B examples/transfers/build.py ../Transfers.html \
  --ink ../Ink-CLI/bin/ink --sdk sdk
node tools/verify_transfers.mjs ../Ink-CLI/bin/ink sdk
~~~

## Verify

In a source checkout, compare fresh Rust and JavaScript results with the
pinned reference. The signed file digest covers the exact package archive
bytes. The host pins the canonical Ink package independently. Formatting
changes can alter one without changing the other.

~~~sh
cargo run --locked --release --features bundled-sandbox --example portable_worker \
  -- target/release/ink 5 32 > build/native-transfer.json
node tools/verify_transfers.mjs target/release/ink build/sdk \
  --native build/native-transfer.json
~~~

For browser tests install the pinned Playwright dependency and browser
engines. On macOS the scripts use installed Chrome by default. Set
`INK_CHROME` to override the Chromium executable. Use `sdk` and the matching
paths from the previous section when testing the prebuilt kit.

~~~sh
npm ci --prefix bench/gpu --ignore-scripts
bench/gpu/node_modules/.bin/playwright-core install chromium firefox webkit
node examples/transfers/verify.mjs build/Transfers.html chromium firefox webkit
node tools/verify_transfers.mjs target/release/ink build/sdk --browser firefox
~~~

The first check opens the file offline and verifies downloaded bytes,
revocation, declined proposals, budgets, both profiles and narrow layouts.
The second starts a temporary loopback server for the SDK and tries
malformed, untrusted, cancelled and stale requests. Two database connections
race to save one revision. The test requires one winner, an intact backup
and rejection of a late revocation before writing. It also accepts
`--browser chromium` and `--browser webkit`. Omit the browser flag for Node.

For host integration see the [transfer API](../../docs/web-sandbox.md#review-a-signed-transfer)
and [Rust example](../portable_worker.rs).
