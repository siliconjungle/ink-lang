use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};
use verified_language::{modules::ModuleLimits, packages, portable::*, snapshot_wire::Schema};

const ID: &str = "ink:sample.counter/v1/Count";
fn original() -> (Catalog, Document) {
    let a = packages::open(Path::new("examples/packages/counter"), None).unwrap();
    let (_, interfaces) = a.compile(ModuleLimits::default()).unwrap();
    let mut c = Catalog::default();
    c.import(&interfaces).unwrap();
    let def = c.definition(ID, 1).unwrap();
    let mut document = Document::default();
    let mut first = def.encode(json!({"value":123})).unwrap();
    first.links.insert("remote".into());
    document.entries.insert("primary".into(), first);
    document
        .entries
        .insert("other".into(), def.encode(json!({"value":11})).unwrap());
    document.entries.insert(
        "remote".into(),
        Record {
            type_id: "ink:remote/v2/Other".into(),
            schema: 9,
            links: BTreeSet::from(["primary".into()]),
            data: vec![255, 0, 1, 12],
        },
    );
    (c, document)
}
fn destination() -> Admission {
    Admission {
        targets: BTreeMap::from([(ID.into(), 2)]),
        required: BTreeSet::from([ID.into()]),
        ..Default::default()
    }
}
fn defaults(c: &mut Catalog) {
    let next = Definition::new(
        ID,
        2,
        "component",
        Schema::Record(vec![
            ("value".into(), Schema::U32),
            ("tag".into(), Schema::Option(Box::new(Schema::String))),
            ("visible".into(), Schema::Bool),
        ]),
    )
    .unwrap()
    .with_default("visible", json!(true))
    .unwrap();
    c.register(next).unwrap();
    c.migrate_with(ID, 1, Migration::AddFields).unwrap();
}
#[test]
fn preflight_defaults_and_unknown_bytes_are_transactional() {
    let (mut c, document) = original();
    let before = document.encode().unwrap();
    assert!(!c.preflight(&document, &destination()).unwrap().compatible());
    defaults(&mut c);
    let mut strict = destination();
    strict.preserve_unknown = false;
    assert!(c.upgrade(&document, &strict).is_err());
    let mut bounded = destination();
    bounded.step_budget = 1;
    assert!(c.upgrade(&document, &bounded).is_err());
    assert_eq!(document.encode().unwrap(), before);
    let (result, plan) = c.upgrade(&document, &destination()).unwrap();
    assert_eq!(plan.steps, 2);
    assert_eq!(plan.decisions["remote"], Decision::Preserve);
    assert_eq!(result.entries["remote"], document.entries["remote"]);
    assert_eq!(
        result.entries["primary"].links,
        document.entries["primary"].links
    );
    let decoded = c
        .definition(ID, 2)
        .unwrap()
        .decode(&result.entries["primary"])
        .unwrap();
    assert_eq!(
        decoded,
        json!({"value":123,"visible":true,"tag":{"None":null}})
    );
    assert_eq!(c.upgrade(&result, &destination()).unwrap().0, result);
    let mut corrupt = document.clone();
    corrupt.entries.get_mut("primary").unwrap().data[20] ^= 1;
    assert!(c.upgrade(&corrupt, &destination()).is_err());
}
#[test]
fn independently_serialized_objects_preserve_cycles_and_cannot_replace_ids() {
    let (_, document) = original();
    let selected = document.select(["primary"]).unwrap();
    assert_eq!(selected.entries.len(), 2);
    assert!(!selected.entries.contains_key("other"));
    let bytes = selected.encode().unwrap();
    let restored = Document::decode(&bytes).unwrap();
    assert_eq!(restored, selected);
    assert!(document.combine(&selected).is_err());
    assert_eq!(Document::default().combine(&selected).unwrap(), selected);
    for i in [0, 7, 35, bytes.len() - 1] {
        let mut invalid = bytes.clone();
        invalid[i] ^= 1;
        assert!(Document::decode(&invalid).is_err());
    }
    for end in 0..bytes.len() {
        assert!(Document::decode(&bytes[..end]).is_err());
    }
}
#[test]
fn exact_numbers_and_version_identity_survive_the_record_boundary() {
    let shape = Schema::Record(vec![("x".into(), Schema::F32), ("n".into(), Schema::U64)]);
    let d = Definition::new("ink:test/v1/N", 7, "resource", shape.clone()).unwrap();
    let r = d
        .encode(json!({"x":{"F32Bits":2141266757u32},"n":u64::MAX}))
        .unwrap();
    assert_eq!(d.encode(d.decode(&r).unwrap()).unwrap(), r);
    let other = Definition::new("ink:test/v1/N", 8, "resource", shape).unwrap();
    assert!(other.decode(&r).is_err());
    let changed = Definition::new("ink:test/v1/N", 7, "resource", Schema::Bool).unwrap();
    assert!(changed.decode(&r).is_err());
}
#[test]
fn durable_upgrades_rollback_recovery_and_stale_writers() {
    let dir = Path::new("build").join(format!(
        "portable-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("data");
    let store = Store::new(&path).unwrap();
    let (mut c, document) = original();
    let initial = store.open().unwrap();
    let v1 = store.commit(&initial, &document).unwrap();
    assert!(store.commit(&initial, &Document::default()).is_err());
    let bytes = fs::read(&path).unwrap();
    assert!(store.upgrade(&mut c, &destination()).is_err());
    assert_eq!(bytes, fs::read(&path).unwrap());
    defaults(&mut c);
    let (v2, _) = store.upgrade(&mut c, &destination()).unwrap();
    assert_eq!(v2.document.revision, 2);
    assert_eq!(v2.document.entries["primary"].schema, 2);
    let restored = store.rollback(&v2).unwrap();
    assert_eq!(restored.document.entries, v1.document.entries);
    assert_eq!(restored.document.revision, 3);
    fs::write(&path, b"partial write").unwrap();
    let fallback = store.open().unwrap();
    assert!(fallback.recovered);
    assert_eq!(fallback.document, v2.document);
    let repaired = store.commit(&fallback, &fallback.document).unwrap();
    assert!(!store.open().unwrap().recovered);
    assert_eq!(store.open().unwrap().document, repaired.document);
    // Identical bytes from the fallback copy still change the decision to
    // repair a save. An earlier no-op review cannot authorize that repair.
    fs::copy(&path, dir.join("data.previous")).unwrap();
    fs::write(&path, b"x").unwrap();
    let same = store.open().unwrap();
    assert!(same.recovered);
    assert_eq!(same.document, repaired.document);
    assert!(store.commit(&repaired, &repaired.document).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"x");
    fs::write(dir.join("data.previous"), b"y").unwrap();
    assert!(store.open().is_err());
}
#[cfg(ink_bundled_guest)]
#[test]
fn an_ink_migration_is_pure_metered_and_rechecked_against_the_destination() {
    use verified_language::sandbox::{Limits, Policy, Rights, Session};
    let archive = packages::open(Path::new("examples/packages/migrate"), None).unwrap();
    let session = || {
        let policy = Policy {
            package_sha256: archive.identity().unwrap(),
            entries: BTreeMap::from([("upgrade".into(), Rights::default())]),
            channels: BTreeMap::new(),
            limits: Limits::default(),
        };
        Box::new(Session::new(&serde_json::to_vec(&archive).unwrap(), policy).unwrap())
    };
    let (mut catalog, doc) = original();
    catalog
        .register(
            Definition::new(
                ID,
                2,
                "component",
                Schema::Record(vec![
                    ("total".into(), Schema::U32),
                    ("archived".into(), Schema::Bool),
                ]),
            )
            .unwrap(),
        )
        .unwrap();
    catalog
        .migrate_with(
            ID,
            1,
            Migration::Ink {
                session: session(),
                entry: "upgrade".into(),
            },
        )
        .unwrap();
    let (result, _) = catalog.upgrade(&doc, &destination()).unwrap();
    assert_eq!(
        catalog
            .definition(ID, 2)
            .unwrap()
            .decode(&result.entries["primary"])
            .unwrap(),
        json!({"total":123,"archived":false})
    );
    let (mut wrong, doc) = original();
    let before = doc.encode().unwrap();
    wrong
        .register(Definition::new(ID, 2, "component", Schema::Bool).unwrap())
        .unwrap();
    wrong
        .migrate_with(
            ID,
            1,
            Migration::Ink {
                session: session(),
                entry: "upgrade".into(),
            },
        )
        .unwrap();
    assert!(wrong.upgrade(&doc, &destination()).is_err());
    assert_eq!(doc.encode().unwrap(), before);
}

#[cfg(all(
    ink_bundled_guest,
    any(
        all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64"),
            target_endian = "little",
            target_pointer_width = "64"
        ),
        target_os = "macos",
        windows
    )
))]
#[path = "support/portable_workers.rs"]
mod workers;
