# Two authors, one save

Run a complete publishing and revocation cycle on your own machine. A draw
package returns a weighted integer. A counter receives the integer and can
emit one bounded event. Only the host chooses the connection. Everything
fits in a temporary directory, including three disposable signing keys.

## Run it

Use Python 3 and a trusted native CLI with the bundled guest. The operating
system must support the restricted worker. The example stops if that worker
cannot start. From the root of the standalone compiler download run

~~~sh
./bin/ink sandbox doctor
python3 -B examples/composition/publish.py --ink ./bin/ink
~~~

In a distribution checkout, use the path to your own bundled build.

~~~sh
python3 -B examples/composition/publish.py --ink ./target/release/ink
~~~

Expect integers **3** and **6** under `totals`. The first step verifies a
signed directory mirror. The second starts a fresh process, restores the save
and repeats the draw from a verified offline cache. The last step revokes
the draw author, refreshes the recipient's catalog and tries again. Look
for three true flags at the end. The third call was refused, the counter's
publisher is still authorized and the save is byte-for-byte unchanged.

## Change a draw

Try different inputs without editing a package.

~~~sh
python3 -B examples/composition/publish.py --ink ./bin/ink --seed 17 --slot 24
~~~

The same seed, named stream, slot and algorithm version produce the same
draw. A different slot can still pick the same bucket. The entire algorithm
is in [draw/lib.ink](../packages/draw/lib.ink).

~~~ink
module Draw;
import "std:random" as rng;

fn draw(seed:u32,slot:u32)->u32 {
    let stream=rng.stream_v1(seed,"draw");
    let choice=rng.weighted_v1(stream,slot,[50,30,15,5]);
    return choice.fold(fn(i)=>i+1,fn(u)=>0);
}
~~~

In a **copy** of the example, change the weights to `[0,0,0,1]` and run
again. Expect a refusal and a new canonical digest. Signing an edit cannot
update the host's allowlist. Review the source, its public API and its
permissions. To approve this local change, replace only `package_sha256`
in [draw/host-policy.json](../packages/draw/host-policy.json) with the reviewed
digest and rerun. The totals should now be **4** and **8**. Each run here
creates a new private registry. Give an actual update a new version before
publication in an existing registry.

## Where authority lives

| Role | Actions in [publish.py](publish.py) |
| --- | --- |
| Authors | Build trusted local source with `package pack`, export a public interface with `package api` and sign the archive independently. |
| Catalog operator | Grant each key one package name, publish each signed release, mirror public objects, and later revoke one publisher. |
| Recipient | Supply the trusted key, policies and [plan](plan.json). Inspect received bytes under isolation, check the full plan again at link time and save only an accepted step. |

The two checked functions are linked by value. The draw has no grant to
read or change the counter. The [counter](../packages/counter/lib.ink)
can read and write its own `Current` and emit `changed` with a payload that
passes the [host rules](../packages/counter/host-policy.json). Look at
`permissions` in the output for the effects checked from the actual code.

Three hashes answer different questions.

* The catalog covers the **exact downloaded bytes**, including file formatting.
* The host policy pins the **canonical package** reported by
  `ink sandbox inspect FILE --isolated`.
* The reviewed plan pins the **public interface** checked by
  `ink sandbox plan ... --isolated --pin NEW_FILE`. A matching signature
  still requires an authorized implementation and the host's grants.

No network service or personal key is used here. In a real deployment, keep
operator and author keys separate, deliver trust and host policy through
an independent channel, and choose the catalog location in the host.
A disconnected client can learn a withdrawal only after receiving a newer
authenticated catalog. Enforce catalog expiry even offline. Only pass your
own trusted sources to ordinary authoring commands. Keep other people's
packages on the restricted recipient path.
