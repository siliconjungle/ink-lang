use super::*;
use data::{Item, Policy, Profile};
use semver::Version;
use verified_language::{
    modules::ModuleLimits,
    portable::{Catalog as Schemas, Document},
};

const DATA: &str = "sample.readings";
const POLICY: &[u8] = include_bytes!("../../examples/data/counter-policy.json");
const ITEMS: &[u8] = include_bytes!("../../examples/data/readings.json");

fn api() -> Vec<u8> {
    let (_, files) = archive().compile(ModuleLimits::default()).unwrap();
    serde_json::to_vec(&files[NAME]).unwrap()
}
fn policy() -> Policy {
    serde_json::from_slice(POLICY).unwrap()
}
fn items() -> Vec<Item> {
    serde_json::from_slice(ITEMS).unwrap()
}
fn profile() -> Profile {
    Profile::from_interface(POLICY, &api()).unwrap()
}
fn pack(p: &Profile) -> Vec<u8> {
    p.pack(Version::new(1, 0, 0), items()).unwrap()
}
fn publish(f: &Fixture, bytes: &[u8]) -> SignedCatalog {
    f.source
        .update(&f.authority, START, None, grant(DATA, &f.author), None)
        .unwrap();
    let proof = Attestation::sign(bytes, &f.author).unwrap();
    f.source
        .update(
            &f.authority,
            START,
            None,
            Change::Publish(proof),
            Some(bytes),
        )
        .unwrap()
}

#[test]
fn packs_are_deterministic_separate_from_sources_and_revocable_even_when_cached() {
    let f = Fixture::new();
    f.publish();
    let p = profile();
    let bytes = pack(&p);
    let mut reversed = items();
    reversed.reverse();
    assert_eq!(bytes, p.pack(Version::new(1, 0, 0), reversed).unwrap());
    let head = publish(&f, &bytes);
    let live = f.connect();
    let receipt = live.verify_object(&bytes).unwrap();
    assert_eq!(receipt.release.format, data::RELEASE);
    assert!(receipt
        .release
        .signing_bytes()
        .unwrap()
        .starts_with(b"ink.data.release.v1\0"));
    assert!(f
        .proof
        .release
        .signing_bytes()
        .unwrap()
        .starts_with(b"ink.release.v1\0"));
    assert!(live.verify_archive(&bytes).is_err());
    assert!(live.verify_archive(&f.bytes).is_ok());
    assert!(live.load_data(&p, &f.bytes, None).is_err());
    let digest = &receipt.release.sha256;
    let verified = live.load_data(&p, &bytes, Some(digest)).unwrap();
    assert_eq!(verified.receipt, receipt);
    let (ticket, body) = p.document(live.catalog(), &bytes, Some(digest)).unwrap();
    assert_eq!(ticket, receipt);
    assert_eq!(body, verified.document.encode().unwrap());
    assert!(std::ptr::eq(
        body.as_ptr(),
        bytes[bytes.len() - body.len()..].as_ptr()
    ));
    assert_eq!(verified.items[0].links, ["second"]);
    assert_eq!(verified.items[1].value["value"], 55);
    assert!(live.load_data(&p, &bytes, Some(&"0".repeat(64))).is_err());
    let mut bad = bytes.clone();
    *bad.last_mut().unwrap() ^= 1;
    assert!(live.load_data(&p, &bad, None).is_err());
    let request = VersionReq::parse("^1").unwrap();
    assert!(live.fetch(DATA, &request, None).is_err());
    let vendor = f.temp.0.join("vendor");
    assert!(live.vendor(DATA, &request, None, &vendor).is_err());
    assert!(!vendor.exists());
    assert_eq!(live.fetch_object(DATA, &request, None).unwrap().0, bytes);
    let copy = Directory::create(&f.temp.0.join("mirror")).unwrap();
    assert_eq!(mirror(&live, &copy).unwrap(), 2);
    let cache = f.temp.0.join("cache");
    let offline = Client::connect(None, &f.trust, &cache, START + 1).unwrap();
    assert!(offline.load_data(&p, &bytes, None).is_ok());
    let revoke = f
        .source
        .update(
            &f.authority,
            START + 2,
            None,
            Change::RevokeArchive(digest.clone()),
            None,
        )
        .unwrap();
    let updated = Client::connect(Some(&f.source), &f.trust, &cache, START + 2).unwrap();
    assert!(updated.load_data(&p, &bytes, None).is_err());
    assert!(live.load_data(&p, &bytes, None).is_err());
    assert!(offline.load_data(&p, &bytes, None).is_err());
    assert!(head.verify(&f.trust, START + 2, Some(&revoke)).is_err());
}

#[test]
fn signed_content_cannot_override_destination_schema_roles_or_budgets() {
    let f = Fixture::new();
    let api = api();
    let p = profile();
    let bytes = pack(&p);
    let verified = publish(&f, &bytes).verify(&f.trust, START, None).unwrap();
    let custom = |edit: fn(&mut Policy)| {
        let mut pol = policy();
        edit(&mut pol);
        Profile::from_interface(&serde_json::to_vec(&pol).unwrap(), &api)
    };
    let exact = custom(|p| {
        p.max_values = 4;
        p.max_links = 1;
        p.max_records = 2;
        p.types[0].max_records = 2;
    })
    .unwrap();
    assert!(exact.open(&verified, &bytes, None).is_ok());
    for change in [
        (|p: &mut Policy| p.max_values = 3) as fn(&mut Policy),
        |p| p.max_links = 0,
        |p| p.max_records = 1,
        |p| p.types[0].max_records = 1,
        |p| p.max_bytes = 16,
        |p| p.package = "sample.elsewhere".into(),
        |p| p.versions = VersionReq::parse("=1.1.0").unwrap(),
        |p| {
            p.types[0].type_id = "ink:sample.counter/v1/Current".into();
            p.types[0].role = "resource".into();
        },
    ] {
        let mut pol = policy();
        change(&mut pol);
        pol.types[0].max_records = pol.types[0].max_records.min(pol.max_records);
        let host = Profile::from_interface(&serde_json::to_vec(&pol).unwrap(), &api).unwrap();
        assert!(host.open(&verified, &bytes, None).is_err());
    }
    assert!(custom(|p| p.types[0].role = "event".into()).is_err());
    assert!(custom(|p| p.types[0].schema = 2).is_err());
    assert!(custom(|p| p.types.push(p.types[0].clone())).is_err());
    assert!(Profile::new(policy(), &Schemas::default()).is_err());
    let mut forged: serde_json::Value = serde_json::from_slice(&api).unwrap();
    forged["exports"]["Count"]["fields"][0][1] = "Bool".into();
    assert!(Profile::from_interface(POLICY, &serde_json::to_vec(&forged).unwrap()).is_err());
}

#[test]
fn signed_malformed_records_cannot_pass_as_opaque_data() {
    let p = profile();
    let bytes = pack(&p);
    let split = 12 + u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    let original = Document::decode(&bytes[split..]).unwrap();
    let mut invalid = vec![];
    let mut bad = original.clone();
    bad.revision = 1;
    invalid.push(bad);
    let mut bad = original.clone();
    bad.entries.get_mut("second").unwrap().type_id = "elsewhere".into();
    invalid.push(bad);
    let mut bad = original.clone();
    bad.entries.get_mut("second").unwrap().schema = 2;
    invalid.push(bad);
    let mut bad = original.clone();
    bad.entries.get_mut("second").unwrap().data[9] ^= 1;
    invalid.push(bad);
    invalid.push(Document::default());
    for doc in invalid {
        let f = Fixture::new();
        let mut signed = bytes[..split].to_vec();
        signed.extend(doc.encode().unwrap());
        let verified = publish(&f, &signed).verify(&f.trust, START, None).unwrap();
        assert!(verified.verify_object(&signed).is_ok());
        assert!(p.open(&verified, &signed, None).is_err());
        assert!(p.document(&verified, &signed, None).is_err());
    }
    for edit in [
        (|rows: &mut Vec<Item>| rows[1].key = "first".into()) as fn(&mut Vec<Item>),
        |rows| rows[0].links.push("second".into()),
        |rows| rows[0].links.push("missing".into()),
        |rows| rows[0].value["extra"] = true.into(),
        |rows| rows[0].value["value"] = (-1).into(),
    ] {
        let mut rows = items();
        edit(&mut rows);
        assert!(p.pack(Version::new(1, 0, 0), rows).is_err());
    }
}

#[test]
fn no_kind_changes_dependencies_or_domain_relabeling() {
    let f = Fixture::new();
    let bytes = pack(&profile());
    let head = publish(&f, &bytes);
    let signed = &head.catalog.releases[0];
    let mut mismatched = signed.clone();
    mismatched.release.format = FORMAT;
    assert!(mismatched.authenticate().is_err());
    let mut dependent = signed.clone();
    dependent
        .release
        .dependencies
        .push(f.proof.release.package.clone());
    dependent.signature = f
        .author
        .sign(&dependent.release.signing_bytes().unwrap())
        .unwrap();
    assert!(dependent.authenticate().is_err());
    let other = head
        .change(&f.authority, START, TTL, grant(NAME, &f.author))
        .unwrap();
    let mut source = f.proof.clone();
    source
        .release
        .dependencies
        .push(signed.release.package.clone());
    source.signature = f
        .author
        .sign(&source.release.signing_bytes().unwrap())
        .unwrap();
    assert!(other
        .change(&f.authority, START, TTL, Change::Publish(source))
        .is_err());
    let mut unit = archive().root;
    unit.manifest.name = DATA.into();
    unit.manifest.version = Version::new(1, 1, 0);
    let collision = Archive::new(unit, BTreeMap::new()).unwrap();
    let proof = Attestation::sign(&serde_json::to_vec(&collision).unwrap(), &f.author).unwrap();
    assert!(other
        .change(&f.authority, START, TTL, Change::Publish(proof))
        .is_err());
}
