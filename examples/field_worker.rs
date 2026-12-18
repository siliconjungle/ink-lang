//! Compare cold and retained isolated workers for the same authorized edit.
//! Trusted local example packages only. Use Workers::verified for releases.
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    sync::atomic::AtomicBool,
    time::Instant,
};
use verified_language::{
    generation::isolated::{Member, Receipt, Workers},
    packages,
    sandbox::{
        guest_digest,
        process::{Quota, WorkerPool},
        Policy,
    },
    LangResult,
};

fn load(name: &str) -> LangResult<(Vec<u8>, Policy)> {
    let path = Path::new("examples/packages").join(name);
    let source = packages::open(&path, None)?;
    let policy = fs::read(path.join("host-policy.json")).map_err(|e| e.to_string())?;
    Ok((
        serde_json::to_vec(&source).map_err(|e| e.to_string())?,
        serde_json::from_slice(&policy).map_err(|e| e.to_string())?,
    ))
}

// This fixture permits four generated colors plus the two authored rows.
// A real host supplies its own validator and persists after successful return.
fn checked(r: &Receipt<'_>, edited: bool) -> LangResult<()> {
    let out = r.output.as_ref().ok_or("incomplete example field")?;
    if !r.isolated || r.demanded != 144 || out.rows.len() != 144 {
        return Err("unexpected generation coverage".into());
    }
    // The 8 by 8 window also reads the upper and left edges of layer 1.
    let mut expected = BTreeSet::new();
    for x in -1..=6 {
        for y in -1..=6 {
            expected.extend([
                (2, [x, y, 0]),
                (1, [x, y, 0]),
                (1, [x - 1, y, 0]),
                (1, [x, y - 1, 0]),
            ]);
        }
    }
    for row in &out.rows {
        let a = row.id.address;
        if !expected.remove(&(a.layer, a.cell)) {
            return Err("unexpected or duplicate cell".into());
        }
        let valid = match (a.layer, a.cell) {
            (_, [0, 0, 0]) => row.id.key == 17 && row.words == [77],
            (_, [1, 0, 0]) if edited => row.id.key == 28 && row.words == [88],
            (2, [1, 0, 0]) => row.id.key == 1 && matches!(row.words, [1..=3]),
            _ => row.id.key == 1 && matches!(row.words, [0..=3]),
        };
        if !valid {
            return Err("unexpected tile, lost pin or ignored exclusion".into());
        }
    }
    if !expected.is_empty() {
        return Err("missing cells".into());
    }
    Ok(())
}
fn median_ms(ns: &[u128]) -> f64 {
    let mut sorted = ns.to_vec();
    sorted.sort_unstable();
    (sorted[sorted.len() / 2] + sorted[(sorted.len() - 1) / 2]) as f64 / 2e6
}
fn main() -> LangResult<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [exe, per_layer, count] = &args[..] else {
        return Err("usage: field_worker INK WORKERS_PER_LAYER PAIRS".into());
    };
    let per_layer: usize = per_layer.parse().map_err(|_| "invalid worker count")?;
    let pairs: usize = count.parse().map_err(|_| "invalid pair count")?;
    if !(1..=2).contains(&per_layer) || !(1..=30).contains(&pairs) {
        return Err("expected 1..2 workers and 1..30 measured pairs".into());
    }
    let ink = fs::canonicalize(exe).map_err(|e| e.to_string())?;
    let packages = [load("fill")?, load("mosaic")?];
    let bindings = || {
        packages
            .iter()
            .enumerate()
            .map(|(i, (archive, policy))| {
                (
                    i as u32 + 1,
                    Member {
                        archive,
                        policy: policy.clone(),
                    },
                )
            })
            .collect::<BTreeMap<_, _>>()
    };
    let mut request: Value = serde_json::from_str(include_str!("regions/start.json")).unwrap();
    request["demand"][0]["high"] = json!([6, 6, 0]);
    let start = serde_json::to_vec(&request).unwrap();
    let edit = include_bytes!("regions/edit.json");
    let patch: Value = serde_json::from_slice(edit).unwrap();
    request["writes"]
        .as_array_mut()
        .unwrap()
        .push(patch["writes"][0].clone());
    let fresh = serde_json::to_vec(&request).unwrap();
    let quota = Quota {
        workers: 8,
        memory_bytes: 4u64 << 30,
        ..Quota::default()
    };
    let pool = WorkerPool::new(quota, quota)?;
    let mut workers = Workers::new(&pool, 7, &ink);
    workers.per_layer = per_layer;
    let cancel = AtomicBool::new(false);
    let begin = Instant::now();
    let mut held = workers.local(&start, bindings())?;
    let preparation = begin.elapsed().as_nanos();
    let begin = Instant::now();
    let initial = held.generate(&start, 144, None, &cancel, |r| checked(r, false))?;
    let first = begin.elapsed().as_nanos();
    let rebuilt = held.generate(&fresh, 144, None, &cancel, |r| checked(r, true))?;
    let mut samples: [Vec<u128>; 2] = Default::default();
    let mut reference = None;
    // A warm-up pair precedes the measured pairs, then alternate the order.
    for i in 0..=pairs {
        for mode in if i % 2 == 0 { [0, 1] } else { [1, 0] } {
            let begin = Instant::now();
            let apply = |r: &Receipt<'_>| {
                if r.evaluated != 4 {
                    return Err("expected four evaluated cells".into());
                }
                let out = r.output.as_ref().ok_or("missing edit")?;
                if out.removed.len() != 2
                    || !out.removed.iter().zip([1, 2]).all(|(id, layer)| {
                        id.address.layer == layer && id.address.cell == [1, 0, 0] && id.key == 1
                    })
                {
                    return Err("unexpected removals".into());
                }
                checked(r, true)
            };
            let proposal = if mode == 0 {
                let mut cold = workers.local(&start, bindings())?;
                cold.generate(edit, 144, Some(initial.resume()), &cancel, apply)?
            } else {
                held.generate(edit, 144, Some(initial.resume()), &cancel, apply)?
            };
            let elapsed = begin.elapsed().as_nanos();
            if proposal.checkpoint != rebuilt.checkpoint
                || reference.get_or_insert_with(|| proposal.receipt.clone()) != &proposal.receipt
            {
                return Err("a field byte or proposal differed".into());
            }
            if i > 0 {
                samples[mode].push(elapsed);
            }
        }
    }
    let used = pool.remaining(7)?.0;
    let launches = quota.starts - used.starts;
    if launches as usize != 2 * per_layer * (pairs + 2) {
        return Err("worker reuse failed".into());
    }
    println!(
        "{}",
        json!({
            "format":1,"isolated":true,"guest_sha256":guest_digest(),"pairs":pairs,
            "workers_per_layer":per_layer,"demanded":144,"edit_cells":4,"launches":launches,
            "checkpoint_sha256":rebuilt.checkpoint_sha256,
            "admission_ns":preparation,"initial_ns":first,
            "median_ms":{"cold":median_ms(&samples[0]),"retained":median_ms(&samples[1])},
            "cold_ns":samples[0],"retained_ns":samples[1]
        })
    );
    Ok(())
}
