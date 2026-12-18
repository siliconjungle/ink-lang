//! Signed, isolated transfer of a selected graph. Run from the repository root.
//! The temporary publisher here is test infrastructure. A deployed destination
//! obtains its own trust anchors and approved digests independently.
#[path = "support/migration_source.rs"]
mod source;

use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    sync::atomic::AtomicBool,
    time::Instant,
};
use verified_language::{
    package_registry::data::{AllowedType, Item, Policy, Profile},
    portable::{
        isolated::{Proposal, Workers},
        Admission, Catalog, Decision, Definition, Document, SignedSelection, Store,
    },
    sandbox::{
        guest_digest,
        process::{Quota, WorkerPool},
    },
    snapshot_wire::Schema,
    LangResult,
};

const ID: &str = "ink:sample.counter/v1/Count";

struct Transfer {
    catalog: Catalog,
    policy: Admission,
    profile: Profile,
    pack: Vec<u8>,
    local: Document,
    expected: Document,
}

fn transfer(n: usize) -> LangResult<Transfer> {
    let old = Definition::new(
        ID,
        1,
        "component",
        Schema::Record(vec![("value".into(), Schema::U32)]),
    )?;
    let new = Definition::new(
        ID,
        2,
        "component",
        Schema::Record(vec![
            ("total".into(), Schema::U32),
            ("archived".into(), Schema::Bool),
        ]),
    )?;
    let mut local = Document::default();
    local
        .entries
        .insert("local".into(), old.encode(json!({"value":0}))?);
    let mut expected = local.clone();
    expected.revision = 2;

    // The signed data profile knows both schemas. Only the counter is active
    // at the destination. Preserve the tag, including its link back to item 0.
    let tag = "ink:optional.labels/v1/Tag";
    let label = Definition::new(
        tag,
        7,
        "component",
        Schema::Record(vec![("label".into(), Schema::U32)]),
    )?;
    let mut opaque = label.encode(json!({"label":12}))?;
    opaque.links.insert("item-0".into());
    expected.entries.insert("tag".into(), opaque);
    let mut items = vec![
        Item {
            key: "tag".into(),
            type_id: tag.into(),
            schema: 7,
            links: vec!["item-0".into()],
            value: json!({"label":12}),
        },
        Item {
            key: "unselected".into(),
            type_id: ID.into(),
            schema: 1,
            links: vec![],
            value: json!({"value":900}),
        },
    ];
    for i in 0..n {
        let key = format!("item-{i}");
        let link = if i + 1 == n {
            "tag".into()
        } else {
            format!("item-{}", i + 1)
        };
        let mut after = new.encode(json!({"total": i+1,"archived":false}))?;
        after.links.insert(link.clone());
        expected.entries.insert(key.clone(), after);
        items.push(Item {
            key,
            type_id: ID.into(),
            schema: 1,
            links: vec![link],
            value: json!({"value":i+1}),
        });
    }
    let mut allowed: Policy = serde_json::from_str(include_str!("data/counter-policy.json"))
        .map_err(|e| e.to_string())?;
    allowed.types.push(AllowedType {
        type_id: tag.into(),
        schema: 7,
        role: "component".into(),
        max_records: 1,
    });
    let mut input = Catalog::default();
    input.register(label)?;
    input.register(old.clone())?;
    let profile = Profile::new(allowed, &input)?;
    let pack = profile.pack(semver::Version::new(1, 0, 0), items)?;
    let mut catalog = Catalog::default();
    catalog.register(old)?;
    catalog.register(new)?;
    let policy = Admission {
        targets: BTreeMap::from([(ID.into(), 2)]),
        required: BTreeSet::from([ID.into()]),
        step_budget: n,
        ..Default::default()
    };
    Ok(Transfer {
        catalog,
        policy,
        profile,
        pack,
        local,
        expected,
    })
}

fn median_ms(samples: &[u128]) -> f64 {
    let mut v = samples.to_vec();
    v.sort_unstable();
    (v[(v.len() - 1) / 2] + v[v.len() / 2]) as f64 / 2e6
}
fn main() -> LangResult<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [exe, pairs, count] = &args[..] else {
        return Err("usage: portable_worker INK PAIRS RECORDS".into());
    };
    let pairs: usize = pairs.parse().map_err(|_| "invalid pair count")?;
    let n: usize = count.parse().map_err(|_| "invalid record count")?;
    if !(1..=30).contains(&pairs) || !(1..=1024).contains(&n) {
        return Err("expected 1..30 measured pairs and 1..1024 records".into());
    }
    let ink = fs::canonicalize(exe).map_err(|e| e.to_string())?;
    let f = source::Fixture::publish()?;
    let t = transfer(n)?;
    let (data_pin, publisher) = f.publish_data(&t.pack)?;
    let client = f.offline()?;
    let select = || SignedSelection::open(&client, &t.profile, &t.pack, &data_pin, ["item-0"]);
    let cancel = AtomicBool::new(false);
    let pool = WorkerPool::new(Quota::default(), Quota::default())?;
    let workers = Workers::new(&pool, 19, &ink);
    let open = || workers.verified(&client, &t.catalog, f.bindings(ID));
    let mut retained = open()?;
    let review = |p: &Proposal<'_>| {
        if p.document != &t.expected
            || p.plan.steps != n
            || !p.source.is_some_and(|s| {
                s.receipt().release.publisher == publisher
                    && s.receipt().release.sha256 == data_pin
                    && s.items().len() == n + 1
            })
            || p.plan.decisions.get("tag") != Some(&Decision::Preserve)
            || !p.bindings.get(&(ID.into(), 1)).is_some_and(|r| {
                r.release.publisher == f.publisher && r.release.sha256 == f.transport
            })
        {
            return Err("transfer differs from the approved result".into());
        }
        Ok(())
    };
    let (mut cold, mut warm) = (Vec::new(), Vec::new());
    let accepted = t.expected.encode()?;
    // The first pair warms both cases. Alternate order. Time through the
    // durable commit, excluding fixture creation, teardown and read-back.
    for i in 0..=pairs {
        for fresh in [i % 2 == 0, i % 2 != 0] {
            let path = f.dir().join(format!("target-{i}-{fresh}"));
            let store = Store::new(&path)?;
            store.commit(&store.open()?, &t.local)?;
            let start = Instant::now();
            let mut new;
            let session = if fresh {
                new = open()?;
                &mut new
            } else {
                &mut retained
            };
            let (result, _) =
                session.import_signed(&store, &select()?, &t.policy, &cancel, review)?;
            let ns = start.elapsed().as_nanos();
            if result.document != t.expected
                || fs::read(&path).map_err(|e| e.to_string())? != accepted
            {
                return Err("published bytes changed".into());
            }
            if i > 0 {
                if fresh {
                    cold.push(ns)
                } else {
                    warm.push(ns)
                }
            }
        }
    }
    let last = Store::new(f.dir().join("revocation"))?;
    let before = last.commit(&last.open()?, &t.local)?.document;
    let denied = retained.import_signed(&last, &select()?, &t.policy, &cancel, |p| {
        review(p)?;
        f.revoke()
    });
    if !denied.is_err_and(|e| e.contains("checkpoint changed")) || last.open()?.document != before {
        return Err("revocation did not block publication".into());
    }
    println!(
        "{}",
        json!({
            "format":"ink-portable-worker-v1",
            "platform":std::env::consts::OS,"architecture":std::env::consts::ARCH,
            "pairs":pairs,"migrations_per_transfer":n,
            "records":t.expected.entries.len(),
            "package_sha256": f.pin, "archive_sha256": f.transport, "guest_sha256": guest_digest(),
            "pack_sha256":data_pin,"pack_bytes": t.pack.len(),"signed_data":true,"signed_converter":true,
            "published_sha256":format!("{:x}",Sha256::digest(&accepted)),
            "published_bytes":accepted.len(),
            "cold_median_ms":median_ms(&cold),"retained_median_ms":median_ms(&warm),
            "cold_ns":cold,"retained_ns":warm,
            "revoked_during_review":"rejected","original_save":"preserved",
        })
    );
    Ok(())
}
