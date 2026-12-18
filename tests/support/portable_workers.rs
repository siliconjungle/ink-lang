use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use verified_language::{
    portable::isolated::Workers,
    sandbox::{
        process::{Quota, WorkerPool},
        Session,
    },
};

#[path = "../../examples/support/migration_source.rs"]
mod source;
use source::Fixture;

const PRINCIPAL: u64 = 17;
const EXE: &str = env!("CARGO_BIN_EXE_ink");
fn pool() -> WorkerPool {
    WorkerPool::new(Quota::default(), Quota::default()).unwrap()
}
fn schema() -> (Catalog, Document, Admission) {
    let (mut c, doc) = original();
    let mut fields = vec![
        ("total".into(), Schema::U32),
        ("archived".into(), Schema::Bool),
    ];
    c.register(Definition::new(ID, 2, "component", Schema::Record(fields.clone())).unwrap())
        .unwrap();
    fields.push(("weight".into(), Schema::U32));
    c.register(
        Definition::new(ID, 3, "component", Schema::Record(fields))
            .unwrap()
            .with_default("weight", json!(12))
            .unwrap(),
    )
    .unwrap();
    c.migrate_with(ID, 2, Migration::AddFields).unwrap();
    let mut admission = destination();
    admission.targets.insert(ID.into(), 3);
    (c, doc, admission)
}

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "requires live restricted worker launch"
)]
fn import_checks_the_closed_selection_and_preserves_unrelated_records() {
    let f = Fixture::publish().unwrap();
    let client = f.offline().unwrap();
    let pool = pool();
    let w = Workers::new(&pool, PRINCIPAL, Path::new(EXE));
    let (catalog, original, admission) = schema();
    let from = original.select(["primary"]).unwrap();
    let frozen = from.encode().unwrap();
    let other = original.select(["other"]).unwrap();
    let store = Store::new(f.dir().join("save")).unwrap();
    let v1 = store.commit(&store.open().unwrap(), &other).unwrap();
    let mut session = w.verified(&client, &catalog, f.bindings(ID)).unwrap();
    let cancel = AtomicBool::new(false);
    let before = pool.remaining(PRINCIPAL).unwrap();
    let mut strict = admission.clone();
    strict.preserve_unknown = false;
    assert!(!session.preflight(&from, &strict).unwrap().compatible());
    let mut limited = admission.clone();
    limited.step_budget = 1;
    assert!(session
        .import(&store, &from, &limited, &cancel, |_| panic!())
        .is_err());
    assert!(session
        .import(&store, &original, &admission, &cancel, |_| panic!())
        .unwrap_err()
        .contains("collision"));
    let mut broken = from.clone();
    broken.entries.remove("remote");
    assert!(session
        .import(&store, &broken, &admission, &cancel, |_| panic!())
        .is_err());
    cancel.store(true, Ordering::Release);
    assert!(session
        .import(&store, &from, &admission, &cancel, |_| panic!())
        .is_err());
    assert_eq!(pool.remaining(PRINCIPAL).unwrap(), before);
    cancel.store(false, Ordering::Release);

    let mut reviewed = None;
    let (loaded, plan) = session
        .import(&store, &from, &admission, &cancel, |p| {
            assert_eq!(p.plan.steps, 2);
            assert_eq!(p.plan.decisions["remote"], Decision::Preserve);
            assert!(!p.plan.decisions.contains_key("other"));
            assert_eq!(
                p.bindings[&(ID.to_owned(), 1)].release.publisher,
                f.publisher
            );
            assert_eq!(p.document.revision, 2);
            assert_eq!(p.document.entries["remote"], from.entries["remote"]);
            assert_eq!(p.document.entries["other"], other.entries["other"]);
            let migrated = &p.document.entries["primary"];
            assert_eq!(migrated.links, from.entries["primary"].links);
            assert_eq!(
                catalog.definition(ID, 3).unwrap().decode(migrated)?,
                json!({"total":123,"archived":false,"weight":12})
            );
            reviewed = Some(p.document.encode()?);
            Ok(())
        })
        .unwrap();
    assert_eq!(plan.steps, 2);
    assert_eq!(reviewed.unwrap(), fs::read(f.dir().join("save")).unwrap());
    assert_eq!(store.open().unwrap().document, loaded.document);
    assert_eq!(from.encode().unwrap(), frozen);
    let restored = store.rollback(&loaded).unwrap();
    assert_eq!(restored.document.entries, v1.document.entries);
    assert_eq!(restored.document.revision, 3);
    let (v4, _) = session
        .upgrade(&store, &admission, &cancel, |_| Ok(()))
        .unwrap();
    assert_eq!(v4.document.entries["other"].schema, 3);
    let before = pool.remaining(PRINCIPAL).unwrap();
    let (same, _) = session
        .upgrade(&store, &admission, &cancel, |p| {
            assert_eq!(p.plan.steps, 0);
            assert_eq!(p.document.revision, 4);
            Ok(())
        })
        .unwrap();
    assert_eq!(same.document, v4.document);
    assert_eq!(pool.remaining(PRINCIPAL).unwrap(), before);
    assert_eq!(
        store.rollback(&same).unwrap().document.entries,
        v1.document.entries
    );
}

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "requires live restricted worker launch"
)]
fn review_rejection_cancellation_stale_writer_and_revocation_cannot_publish() {
    let f = Fixture::publish().unwrap();
    let pool = pool();
    let (catalog, doc, admission) = schema();
    let w = Workers::new(&pool, PRINCIPAL, Path::new(EXE));
    let mut session = w
        .verified(&f.offline().unwrap(), &catalog, f.bindings(ID))
        .unwrap();
    let cancel = AtomicBool::new(false);
    let path = f.dir().join("save");
    let store = Store::new(&path).unwrap();
    let initial = store.commit(&store.open().unwrap(), &doc).unwrap();
    let frozen = fs::read(&path).unwrap();
    let reject = session.upgrade(&store, &admission, &cancel, |_| Err("host refused".into()));
    assert_eq!(reject.unwrap_err(), "host refused");
    let stop = session.upgrade(&store, &admission, &cancel, |_| {
        cancel.store(true, Ordering::Release);
        Ok(())
    });
    assert!(stop.unwrap_err().contains("cancelled"));
    cancel.store(false, Ordering::Release);
    let scope = fs::read_dir(f.dir().join("cache"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(scope.join(".ink-writer.lock"))
        .unwrap();
    let busy = session.upgrade(&store, &admission, &cancel, |_| {
        lock.try_lock().unwrap();
        Ok(())
    });
    assert!(busy.unwrap_err().contains("registry busy"));
    drop(lock);
    assert_eq!(fs::read(&path).unwrap(), frozen);
    let previous = f.dir().join("save.previous");
    assert!(!previous.exists());
    let shortened = doc.select(["other"]).unwrap();
    let stale = session.upgrade(&store, &admission, &cancel, |_| {
        store.commit(&initial, &shortened)?;
        Ok(())
    });
    assert!(stale.unwrap_err().contains("stale"));
    assert_eq!(store.open().unwrap().document.entries, shortened.entries);
    let winning = fs::read(&path).unwrap();
    let denied = session.upgrade(&store, &admission, &cancel, |p| {
        assert_eq!(p.document.revision, 3);
        f.revoke()
    });
    assert!(denied.unwrap_err().contains("checkpoint changed"));
    let before = pool.remaining(PRINCIPAL).unwrap();
    assert!(session
        .upgrade(&store, &admission, &cancel, |_| panic!())
        .unwrap_err()
        .contains("checkpoint changed"));
    assert!(w
        .verified(&f.offline().unwrap(), &catalog, f.bindings(ID))
        .is_err());
    assert_eq!(pool.remaining(PRINCIPAL).unwrap(), before);
    assert_eq!(fs::read(&path).unwrap(), winning);
    assert_eq!(fs::read(&previous).unwrap(), frozen);
}

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "requires live restricted worker launch"
)]
fn bad_bindings_embedded_sessions_and_incompatible_outputs_fail_closed() {
    let f = Fixture::publish().unwrap();
    let cli = f.dir().join("cli.inkpkg");
    assert!(std::process::Command::new(EXE)
        .args(["package", "pack", "examples/packages/migrate", "-o"])
        .arg(&cli)
        .output()
        .unwrap()
        .status
        .success());
    assert_eq!(fs::read(cli).unwrap(), f.bytes);
    assert_ne!(f.pin, f.transport);
    let signed = f.offline().unwrap();
    let receipt = signed.verify_package(&f.bytes, &f.pin).unwrap();
    assert_eq!(receipt.release.sha256, f.transport);
    assert!(signed.verify_package(&f.bytes, &f.transport).is_err());
    let compact =
        serde_json::to_vec(&serde_json::from_slice::<packages::Archive>(&f.bytes).unwrap())
            .unwrap();
    assert!(signed.verify_package(&compact, &f.pin).is_err());
    let pool = pool();
    let client = f.offline().unwrap();
    let (mut c, doc) = original();
    c.register(Definition::new(ID, 2, "component", Schema::Bool).unwrap())
        .unwrap();
    let other = "ink:zz.other/v1/Count";
    for v in 1..=2 {
        c.register(Definition::new(other, v, "component", Schema::U32).unwrap())
            .unwrap();
    }
    let w = Workers::new(&pool, PRINCIPAL, Path::new(EXE));
    let before = pool.remaining(PRINCIPAL).unwrap();
    let mut rights = f.bindings(ID);
    rights
        .values_mut()
        .next()
        .unwrap()
        .policy
        .entries
        .get_mut("upgrade")
        .unwrap()
        .reads
        .insert("secret".into());
    assert!(w.verified(&client, &c, rights).is_err());
    let mut pins = f.bindings(other);
    pins.values_mut().next().unwrap().policy.package_sha256 = "00".repeat(32);
    pins.extend(f.bindings(ID));
    assert!(w.verified(&client, &c, pins).is_err());
    let mut bytes = f.bytes.clone();
    bytes.push(b' ');
    let mut tampered = f.bindings(other);
    tampered.values_mut().next().unwrap().archive = &bytes;
    tampered.extend(f.bindings(ID));
    assert!(w.verified(&client, &c, tampered).is_err());
    assert_eq!(pool.remaining(PRINCIPAL).unwrap(), before);

    let cancel = AtomicBool::new(false);
    let store = Store::new(f.dir().join("save")).unwrap();
    let original = store.commit(&store.open().unwrap(), &doc).unwrap();
    let mut invalid = w.verified(&client, &c, f.bindings(ID)).unwrap();
    assert!(invalid
        .upgrade(&store, &destination(), &cancel, |_| panic!())
        .is_err());
    assert_eq!(store.open().unwrap().document, original.document);
    drop(invalid);

    // A verified session must never fall back to an embedded implementation.
    let m = f.bindings(ID).into_values().next().unwrap();
    let session = Box::new(Session::new(m.archive, m.policy).unwrap());
    c.migrate_with(
        ID,
        1,
        Migration::Ink {
            session,
            entry: "upgrade".into(),
        },
    )
    .unwrap();
    assert!(w.verified(&client, &c, f.bindings(ID)).is_err());
    let mut restricted = w.verified(&client, &c, f.bindings(other)).unwrap();
    let before = pool.remaining(PRINCIPAL).unwrap();
    let plan = restricted.preflight(&doc, &destination()).unwrap();
    assert!(plan.blocked.iter().any(|e| e.contains("embedded")));
    assert!(restricted
        .upgrade(&store, &destination(), &cancel, |_| panic!())
        .is_err());
    assert_eq!(pool.remaining(PRINCIPAL).unwrap(), before);
    assert_eq!(store.open().unwrap().document, original.document);
}

fn readings(
    f: &Fixture,
    c: &Catalog,
) -> (
    verified_language::package_registry::data::Profile,
    Vec<u8>,
    String,
    String,
) {
    use verified_language::package_registry::data::Profile;
    let rule =
        serde_json::from_str(include_str!("../../examples/data/counter-policy.json")).unwrap();
    let profile = Profile::new(rule, c).unwrap();
    let items = serde_json::from_str(include_str!("../../examples/data/readings.json")).unwrap();
    let pack = profile.pack(semver::Version::new(1, 0, 0), items).unwrap();
    let (pin, publisher) = f.publish_data(&pack).unwrap();
    (profile, pack, pin, publisher)
}

#[test]
fn signed_data_only_install_checks_subset_revision_and_revocation() {
    let f = Fixture::publish().unwrap();
    let (c, _) = original();
    let (profile, pack, pin, publisher) = readings(&f, &c);
    let client = f.offline().unwrap();
    let select = |key| SignedSelection::open(&client, &profile, &pack, &pin, [key]);
    assert!(select("absent").is_err());
    assert!(SignedSelection::open(&client, &profile, &pack, &pin, []).is_err());
    assert!(SignedSelection::open(&client, &profile, &pack, &f.pin, ["first"]).is_err());
    let mut bad = pack.clone();
    *bad.last_mut().unwrap() ^= 1;
    assert!(SignedSelection::open(&client, &profile, &bad, &pin, ["second"]).is_err());
    let one = select("second").unwrap();
    assert_eq!(one.receipt().release.publisher, publisher);
    assert_eq!(one.items().len(), 1);
    assert_eq!(one.items()[0].value, json!({"value":55}));
    let store = Store::new(f.dir().join("data-only")).unwrap();
    assert!(one.install(&store, |_| Err("range".into())).is_err());
    assert!(!f.dir().join("data-only").exists());
    let accepted = one
        .install(&store, |d| {
            assert_eq!(d.revision, 1);
            assert_eq!(d.entries, one.document().entries);
            Ok(())
        })
        .unwrap();
    assert_eq!(store.open().unwrap().document, accepted.document);
    let both = select("first").unwrap();
    assert_eq!(both.items().len(), 2);
    assert!(both.install(&store, |_| panic!()).is_err());
    let empty = Store::new(f.dir().join("other")).unwrap();
    let denied = both.install(&empty, |_| f.revoke_publisher(&publisher, &pin));
    assert!(denied.unwrap_err().contains("checkpoint changed"));
    assert!(both.install(&empty, |_| panic!()).is_err());
    assert!(select("first").is_err());
    assert_eq!(empty.open().unwrap().document, Document::default());
    // Retirement applies to new decisions. No implicit deletion of installed data.
    assert_eq!(store.open().unwrap().document, accepted.document);
}

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "requires live restricted worker launch"
)]
fn migration_and_data_authorities_are_independent_and_may_share_a_checkpoint() {
    for same in [false, true] {
        let code = Fixture::publish().unwrap();
        let separate = (!same).then(|| Fixture::publish().unwrap());
        let data = separate.as_ref().unwrap_or(&code);
        let (catalog, _, admission) = schema();
        let (profile, pack, pin, publisher) = readings(data, &catalog);
        let pair =
            SignedSelection::open(&data.offline().unwrap(), &profile, &pack, &pin, ["first"])
                .unwrap();
        let pool = pool();
        let w = Workers::new(&pool, PRINCIPAL, Path::new(EXE));
        let mut migrations = w
            .verified(&code.offline().unwrap(), &catalog, code.bindings(ID))
            .unwrap();
        let run = AtomicBool::new(false);
        let dest = Store::new(code.dir().join("target")).unwrap();
        let (saved, _) = migrations
            .import_signed(&dest, &pair, &admission, &run, |p| {
                let source = p.source.unwrap();
                let converter = &p.bindings[&(ID.to_owned(), 1)];
                assert_eq!(source.receipt().release.publisher, publisher);
                assert_eq!(source.receipt().authority == converter.authority, same);
                assert_ne!(
                    source.receipt().release.publisher,
                    converter.release.publisher
                );
                assert_eq!(source.items().len(), 2);
                assert_eq!(p.plan.steps, 4);
                for item in source.items() {
                    let next = catalog
                        .definition(ID, 3)
                        .unwrap()
                        .decode(&p.document.entries[&item.key])?;
                    assert_eq!(next["total"], item.value["value"]);
                    assert_eq!(next["weight"], 12);
                }
                Ok(())
            })
            .unwrap();
        let empty = Store::new(code.dir().join("empty")).unwrap();
        let deny = migrations.import_signed(&empty, &pair, &admission, &run, |_| {
            data.revoke_publisher(&publisher, &pin)
        });
        assert!(deny.unwrap_err().contains("checkpoint changed"));
        let before = pool.remaining(PRINCIPAL).unwrap();
        assert!(migrations
            .import_signed(&empty, &pair, &admission, &run, |_| panic!())
            .is_err());
        assert_eq!(pool.remaining(PRINCIPAL).unwrap(), before);
        assert_eq!(empty.open().unwrap().document, Document::default());
        assert_eq!(dest.open().unwrap().document, saved.document);
        assert!(code.offline().unwrap().verify_archive(&code.bytes).is_ok());
    }
}
