//! Offline trust, policy, storage and sandbox admission regressions. The live
//! loopback GET/conditional PUT test is in tools/check_package_registry.py.
use semver::VersionReq;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::PathBuf, process::Command};
use verified_language::{
    package_registry::*,
    packages::{self, Archive},
    sandbox,
};

const START: u64 = 1_900_000_000;
const TTL: u64 = 90;
const NAME: &str = "sample.counter";
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let mut random = [0; 12];
        getrandom::fill(&mut random).unwrap();
        let path = std::env::temp_dir().join(format!("ink-registry-{:x}", Sha256::digest(random)));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
struct Fixture {
    temp: Temp,
    authority: KeyFile,
    author: KeyFile,
    source: Directory,
    trust: Trust,
    bytes: Vec<u8>,
    proof: Attestation,
}
fn archive() -> Archive {
    packages::open("examples/packages/counter".as_ref(), None).unwrap()
}
fn grant(name: &str, author: &KeyFile) -> Change {
    Change::Grant(Grant {
        package: name.into(),
        publisher: author.public_key(),
    })
}
impl Fixture {
    fn new() -> Self {
        let temp = Temp::new();
        let authority = KeyFile::generate(&temp.0.join("operator")).unwrap();
        let author = KeyFile::generate(&temp.0.join("publisher")).unwrap();
        let base = temp.0.join("one");
        let trust = Directory::initialize(&base, "community.random".into(), &authority, START, TTL)
            .unwrap();
        let source = Directory::open(&base).unwrap();
        let bytes = serde_json::to_vec(&archive()).unwrap();
        let proof = Attestation::sign(&bytes, &author).unwrap();
        Self {
            temp,
            authority,
            author,
            source,
            trust,
            bytes,
            proof,
        }
    }
    fn publish(&self) -> SignedCatalog {
        self.source
            .update(
                &self.authority,
                START,
                None,
                grant(NAME, &self.author),
                None,
            )
            .unwrap();
        self.source
            .update(
                &self.authority,
                START,
                None,
                Change::Publish(self.proof.clone()),
                Some(&self.bytes),
            )
            .unwrap()
    }
    fn connect(&self) -> Client<'_> {
        Client::connect(
            Some(&self.source),
            &self.trust,
            &self.temp.0.join("cache"),
            START,
        )
        .unwrap()
    }
}
#[test]
fn preview_is_read_only_and_publication_requires_the_reviewed_head() {
    let f = Fixture::new();
    let key = f.authority.public_key();
    let head = || f.source.catalog().unwrap().unwrap();
    let empty = || {
        assert!(f
            .source
            .archive(&f.proof.release.sha256, f.bytes.len())
            .unwrap()
            .is_none());
    };
    let review = |key: &str, bytes: &[u8]| {
        SignedCatalog::from_bytes(&head())
            .unwrap()
            .review_publication(key, START, TTL, &f.proof, bytes)
    };
    assert!(review(&key, &f.bytes).is_err());
    f.source
        .update(&f.authority, START, None, grant(NAME, &f.author), None)
        .unwrap();
    let before = head();
    assert!(review(&f.author.public_key(), &f.bytes).is_err());
    assert!(review(&key, &f.bytes[1..]).is_err());
    review(&key, &f.bytes).unwrap();
    assert_eq!(head(), before);
    empty();
    let publish = |head: &[u8]| {
        f.source.update_if(
            &f.authority,
            START,
            None,
            Change::Publish(f.proof.clone()),
            Some(&f.bytes),
            Some(&format!("{:x}", Sha256::digest(head))),
        )
    };
    f.source
        .update(&f.authority, START, None, Change::Renew, None)
        .unwrap();
    let after = head();
    assert!(publish(&before)
        .unwrap_err()
        .contains("changed since review"));
    assert_eq!(head(), after);
    empty();
    publish(&after).unwrap();
    assert!(review(&key, &f.bytes).is_err());
}

#[test]
fn immutable_content_and_local_key_boundaries() {
    let f = Fixture::new();
    assert!(KeyFile::generate(&f.temp.0.join("operator")).is_err());
    assert!(KeyFile::generate(&f.temp.0.join("one/private")).is_err());
    assert_eq!(
        KeyFile::open(&f.temp.0.join("operator"))
            .unwrap()
            .public_key(),
        f.authority.public_key()
    );
    assert!(f.source.archive("../outside", 10).is_err());
    let before = f.source.catalog().unwrap().unwrap();
    assert!(f
        .source
        .update(
            &f.authority,
            START,
            None,
            Change::Publish(f.proof.clone()),
            Some(&f.bytes)
        )
        .is_err());
    assert!(f
        .source
        .update(&f.author, START, None, grant(NAME, &f.author), None)
        .is_err());
    assert_eq!(f.source.catalog().unwrap().unwrap(), before);
    let published = f.publish();
    assert!(f.source.put_catalog(Some(&before), &before).is_err());
    assert!(f
        .source
        .update(
            &f.authority,
            START,
            None,
            Change::Publish(f.proof.clone()),
            Some(&f.bytes)
        )
        .is_err());
    assert_eq!(
        published.to_bytes().unwrap(),
        f.source.catalog().unwrap().unwrap()
    );
    assert!(f
        .source
        .put_archive(&f.proof.release.sha256, b"damaged")
        .is_err());
    let mut amended = f.bytes.clone();
    amended.push(b' ');
    assert!(f.proof.check_bytes(&amended).is_err());
    let mut forged = f.proof.clone();
    forged.release.bytes += 1;
    assert!(forged.authenticate().is_err());
    let mut wrong_key = f.proof.clone();
    wrong_key.release.publisher = f.authority.public_key();
    assert!(wrong_key.authenticate().is_err());
    let mut duplicate = serde_json::to_string(&f.proof).unwrap();
    duplicate.insert_str(1, "\"signature\":\"x\",");
    assert!(Attestation::from_bytes(duplicate.as_bytes()).is_err());
    assert!(Attestation::from_bytes(&vec![0; MAX_ATTESTATION + 1]).is_err());
    #[cfg(unix)]
    {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let file = f.temp.0.join("operator");
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        symlink(&file, f.temp.0.join("alias")).unwrap();
        assert!(KeyFile::open(&f.temp.0.join("alias")).is_err());
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(KeyFile::open(&file).is_err());
    }
}
#[test]
fn rejects_expiry_conflicting_history_downgrade_and_cross_scope_replay() {
    let f = Fixture::new();
    let latest = f.publish();
    let authorize = |head: &SignedCatalog, trust: &Trust, now, old: Option<&SignedCatalog>| {
        head.clone().verify(trust, now, old)
    };
    assert!(authorize(&latest, &f.trust, START - 1, None).is_err());
    assert!(authorize(&latest, &f.trust, START + TTL, None).is_err());
    let mut narrow = f.trust.clone();
    narrow.max_age_seconds = 1;
    assert!(authorize(&latest, &narrow, START + 1, None).is_err());
    narrow = f.trust.clone();
    narrow.min_sequence = 4;
    assert!(authorize(&latest, &narrow, START, None).is_err());
    narrow = f.trust.clone();
    narrow.registry = "elsewhere".into();
    assert!(authorize(&latest, &narrow, START, None).is_err());
    narrow = f.trust.clone();
    narrow.authority = f.author.public_key();
    assert!(authorize(&latest, &narrow, START, None).is_err());
    let mut tampered = latest.clone();
    tampered.catalog.expires += 1;
    assert!(authorize(&tampered, &f.trust, START, None).is_err());
    let newer = latest
        .change(&f.authority, START + 1, TTL, Change::Renew)
        .unwrap();
    let fork = latest
        .change(&f.authority, START + 1, TTL + 1, Change::Renew)
        .unwrap();
    assert!(authorize(&newer, &f.trust, START + 2, Some(&latest)).is_ok());
    assert!(authorize(&fork, &f.trust, START + 2, Some(&newer)).is_err());
    assert!(authorize(&latest, &f.trust, START + 2, Some(&newer)).is_err());
    let restored = latest
        .change(&f.authority, START + TTL + 10, TTL, Change::Renew)
        .unwrap();
    assert!(authorize(&restored, &f.trust, START + TTL + 11, Some(&latest)).is_ok());
    let revoked = latest
        .change(
            &f.authority,
            START,
            TTL,
            Change::RevokePublisher(f.author.public_key()),
        )
        .unwrap();
    let rewrite = newer
        .change(&f.authority, START + 2, TTL, Change::Renew)
        .unwrap();
    assert!(authorize(&rewrite, &f.trust, START + 3, Some(&revoked)).is_err());
}
#[test]
fn moving_a_mirror_keeps_revocations_and_offline_freshness() {
    let f = Fixture::new();
    f.publish();
    let cache = f.temp.0.join("cache");
    let dest = Directory::create(&f.temp.0.join("moved")).unwrap();
    let client = f.connect();
    assert_eq!(mirror(&client, &dest).unwrap(), 1);
    let v = VersionReq::parse("^1.0").unwrap();
    let (bytes, receipt) = client.fetch(NAME, &v, None).unwrap();
    assert_eq!(bytes, f.bytes);
    assert_eq!(receipt.release, f.proof.release);
    assert!(client
        .fetch(
            NAME,
            &VersionReq::parse("=2").unwrap(),
            Some(&receipt.release.sha256)
        )
        .is_err());
    let offline = Client::connect(None, &f.trust, &cache, START + 1).unwrap();
    assert_eq!(offline.fetch(NAME, &v, None).unwrap().0, f.bytes);
    assert!(offline.ensure_fresh(START + TTL).is_err());
    assert!(Client::connect(None, &f.trust, &cache, START + TTL).is_err());
    let objects = fs::read_dir(f.temp.0.join("moved/objects"))
        .unwrap()
        .count();
    assert_eq!(objects, 1);
    f.source
        .update(
            &f.authority,
            START + 1,
            None,
            Change::RevokeArchive(f.proof.release.sha256.clone()),
            None,
        )
        .unwrap();
    let revoked = Client::connect(Some(&f.source), &f.trust, &cache, START + 1).unwrap();
    assert!(revoked
        .fetch(NAME, &v, None)
        .unwrap_err()
        .contains("revoked"));
    assert!(Client::connect(Some(&dest), &f.trust, &cache, START + 2).is_err());
    let offline = Client::connect(None, &f.trust, &cache, START + 2).unwrap();
    assert!(offline.catalog().verify_archive(&bytes).is_err());
    assert!(client
        .verify_archive(&bytes)
        .unwrap_err()
        .contains("checkpoint changed"));
    assert!(client
        .fetch(NAME, &v, None)
        .unwrap_err()
        .contains("checkpoint changed"));
    assert_eq!(mirror(&revoked, &dest).unwrap(), 0);
    assert!(mirror(&client, &dest).is_err());
    let mut other = f.trust.clone();
    other.registry = "new".into();
    assert!(Client::connect(None, &other, &cache, START + 2).is_err());
}
#[test]
fn authorization_covers_every_locked_unit_and_rechecks_local_policy() {
    let f = Fixture::new();
    let child = archive().root;
    let mut parent = child.clone();
    parent.manifest.name = "sample.derived".into();
    parent.manifest.dependencies =
        serde_json::from_str(r#"{"dep":{"name":"sample.counter","version":"^1"}}"#).unwrap();
    let author = KeyFile::generate(&f.temp.0.join("other")).unwrap();
    let bundle = |child| {
        serde_json::to_vec(
            &Archive::new(parent.clone(), BTreeMap::from([(NAME.into(), child)])).unwrap(),
        )
        .unwrap()
    };
    let bytes = bundle(child.clone());
    let proof = Attestation::sign(&bytes, &author).unwrap();
    let publish = |a: Attestation, b: &[u8]| {
        f.source
            .update(&f.authority, START, None, Change::Publish(a), Some(b))
    };
    f.source
        .update(
            &f.authority,
            START,
            None,
            grant("sample.derived", &author),
            None,
        )
        .unwrap();
    assert!(publish(proof.clone(), &bytes).is_err());
    f.publish();
    let mut altered = child;
    altered
        .sources
        .get_mut("lib.ink")
        .unwrap()
        .push_str("// change\n");
    let unapproved = bundle(altered);
    assert!(publish(
        Attestation::sign(&unapproved, &author).unwrap(),
        &unapproved
    )
    .is_err());
    let head = publish(proof, &bytes).unwrap();
    let mut policy = f.trust.clone();
    policy.allow.push(Grant {
        package: "sample.derived".into(),
        publisher: author.public_key(),
    });
    assert!(head
        .clone()
        .verify(&policy, START, None)
        .unwrap()
        .verify_archive(&bytes)
        .is_err());
    policy.allow.clear();
    policy.blocked_archives.push(f.proof.release.sha256.clone());
    assert!(head
        .clone()
        .verify(&policy, START, None)
        .unwrap()
        .verify_archive(&bytes)
        .is_err());
    assert!(head
        .verify(&f.trust, START, None)
        .unwrap()
        .verify_archive(&bytes)
        .is_ok());
    f.source
        .update(
            &f.authority,
            START,
            None,
            Change::RevokePublisher(f.author.public_key()),
            None,
        )
        .unwrap();
    let client = f.connect();
    assert_eq!(client.catalog().entries().count(), 0);
    assert!(client
        .catalog()
        .verify_archive(&bytes)
        .unwrap_err()
        .contains("dependency"));
    assert!(f
        .source
        .update(
            &f.authority,
            START,
            None,
            grant("sample.new", &f.author),
            None
        )
        .is_err());
}

#[cfg(feature = "registry-http")]
#[test]
fn transports_reject_unscoped_secrets_and_insecure_networks() {
    for url in [
        "http://example.invalid/",
        "https://user@example.invalid/",
        "https://example.invalid?key=abc",
        "https://example.invalid/#redirect",
        "file:///some/path",
        "https://example.invalid/\n",
    ] {
        assert!(Http::new(url, None).is_err(), "{url}");
    }
    assert!(Http::new("http://127.0.0.1:4567/path", Some("unavailable")).is_err());
    assert!(Http::new("https://example.invalid/", Some("a\rb")).is_err());
    let transport = Http::new("https://example.invalid/path", None).unwrap();
    assert!(transport.archive("../file", 4).is_err());
}

#[test]
fn sandbox_rechecks_cached_bytes_before_opening_state() {
    let temp = Temp::new();
    let root = temp.0.join("registry");
    let file = temp.0.join("pkg.inkpkg");
    let trust = temp.0.join("trust.json");
    let cache = temp.0.join("cache");
    let state = temp.0.join("state.json");
    let authority = KeyFile::generate(&temp.0.join("authority")).unwrap();
    let author = KeyFile::generate(&temp.0.join("signer")).unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let policy = Directory::initialize(&root, "scope".into(), &authority, now, 3600).unwrap();
    fs::write(&trust, serde_json::to_vec(&policy).unwrap()).unwrap();
    let source = Directory::open(&root).unwrap();
    source
        .update(&authority, now, None, grant(NAME, &author), None)
        .unwrap();
    let bytes = serde_json::to_vec(&archive()).unwrap();
    fs::write(&file, &bytes).unwrap();
    source
        .update(
            &authority,
            now,
            None,
            Change::Publish(Attestation::sign(&bytes, &author).unwrap()),
            Some(&bytes),
        )
        .unwrap();
    let invoke = |offline| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_ink"));
        cmd.args(["sandbox", "run"])
            .arg(&file)
            .args([
                "examples/packages/counter/host-policy.json",
                "examples/packages/counter/calls.json",
                "--state",
            ])
            .arg(&state)
            .arg("--trust")
            .arg(&trust)
            .arg("--cache")
            .arg(&cache);
        if offline {
            cmd.arg("--offline");
        } else {
            cmd.arg("--source").arg(&root);
        }
        cmd.output().unwrap()
    };
    let before = if sandbox::available() {
        let run = invoke(false);
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        let report: serde_json::Value = serde_json::from_slice(&run.stdout).unwrap();
        assert_eq!(
            report["provenance"]["release"]["publisher"],
            author.public_key()
        );
        fs::read(&state).unwrap()
    } else {
        fs::write(&state, b"untouched").unwrap();
        b"untouched".to_vec()
    };
    source
        .update(
            &authority,
            now,
            None,
            Change::RevokePublisher(author.public_key()),
            None,
        )
        .unwrap();
    for offline in [false, true] {
        let denied = invoke(offline);
        assert!(!denied.status.success());
        assert!(
            String::from_utf8_lossy(&denied.stderr).contains("revoked"),
            "{}",
            String::from_utf8_lossy(&denied.stderr)
        );
        assert_eq!(fs::read(&state).unwrap(), before);
    }
}

#[cfg(ink_bundled_guest)]
#[test]
fn process_worker_rechecks_trust_during_review_and_rejects_stale_restarts() {
    use sandbox::process::{Mode, ProcessLimits, Worker};
    let f = Fixture::new();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let head = SignedCatalog::create(f.trust.registry.clone(), &f.authority, now, 3600)
        .unwrap()
        .change(&f.authority, now, 3600, grant(NAME, &f.author))
        .unwrap()
        .change(&f.authority, now, 3600, Change::Publish(f.proof.clone()))
        .unwrap();
    let revoked = head
        .change(
            &f.authority,
            now,
            3600,
            Change::RevokePublisher(f.author.public_key()),
        )
        .unwrap();
    let initial = head.to_bytes().unwrap();
    let updated = revoked.to_bytes().unwrap();
    let spawn = || {
        Worker::spawn(
            env!("CARGO_BIN_EXE_ink").as_ref(),
            Mode::Registry(&f.trust),
            ProcessLimits::default(),
        )
        .unwrap()
    };
    let mut worker = spawn();
    let policy = serde_json::from_str(include_str!(
        "../examples/packages/counter/host-policy.json"
    ))
    .unwrap();
    assert!(worker.open(&f.bytes, &policy, None).is_err());
    let catalog = worker.refresh(&initial, None).unwrap();
    assert!(catalog.active);
    assert_eq!(catalog.signature, head.signature);
    assert!(
        worker
            .refresh_offline(&initial, &head.signature)
            .unwrap()
            .active
    );
    let mut online = f.trust.clone();
    online.max_offline_age_seconds = Some(0);
    let mut locked = Worker::spawn(
        env!("CARGO_BIN_EXE_ink").as_ref(),
        Mode::Registry(&online),
        ProcessLimits::default(),
    )
    .unwrap();
    assert!(locked
        .refresh_offline(&initial, &head.signature)
        .unwrap_err()
        .contains("offline reuse disabled"));
    assert!(locked.open(&f.bytes, &policy, None).is_err());
    assert!(locked.refresh(&initial, None).unwrap().active);
    locked.close();
    let opened = worker.open(&f.bytes, &policy, None).unwrap();
    assert_eq!(opened.provenance.unwrap().sequence, catalog.sequence);
    let save = worker.save().unwrap();
    let mut first = worker.propose("add", &serde_json::json!([1])).unwrap();
    assert!(first.refresh(b"malformed", None).is_err());
    assert!(first.accept().is_err());
    assert!(worker.propose("add", &serde_json::json!([1])).is_err());
    assert_eq!(worker.save().unwrap(), save);
    worker.refresh(&initial, None).unwrap();
    let mut proposal = worker.propose("add", &serde_json::json!([1])).unwrap();
    let next = proposal
        .refresh(&updated, Some((&initial, &catalog.signature)))
        .unwrap();
    assert!(!next.active);
    assert!(proposal.accept().is_err());
    assert!(worker.status(None).unwrap().disabled);
    assert_eq!(worker.save().unwrap(), save);
    assert!(worker.refresh(&initial, None).is_err());
    worker.close();
    let mut again = spawn();
    assert!(again
        .refresh(&initial, Some((&updated, &next.signature)))
        .is_err());
    assert!(again
        .refresh(&initial, Some((&initial, &next.signature)))
        .is_err());
    again
        .refresh(&updated, Some((&updated, &next.signature)))
        .unwrap();
    assert!(again.open(&f.bytes, &policy, Some(&save)).is_err());
}

#[cfg(ink_bundled_guest)]
#[test]
fn composition_uses_one_catalog_and_rejects_revocation_without_overwriting_state() {
    use serde_json::Value;
    let temp = Temp::new();
    let root = temp.0.join("registry");
    let trust = temp.0.join("trust.json");
    let cache = temp.0.join("cache");
    let state = temp.0.join("state.json");
    let authority = KeyFile::generate(&temp.0.join("authority")).unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let policy = Directory::initialize(&root, "scope".into(), &authority, now, 3600).unwrap();
    fs::write(&trust, serde_json::to_vec(&policy).unwrap()).unwrap();
    let source = Directory::open(&root).unwrap();
    let install = |name: &str| {
        let author = KeyFile::generate(&temp.0.join(format!("{name}.key"))).unwrap();
        let path = PathBuf::from("examples/packages").join(name);
        let package = packages::open(&path, None).unwrap();
        source
            .update(
                &authority,
                now,
                None,
                grant(&package.root.manifest.name, &author),
                None,
            )
            .unwrap();
        let bytes = serde_json::to_vec(&package).unwrap();
        let file = temp.0.join(format!("{name}.inkpkg"));
        fs::write(&file, &bytes).unwrap();
        source
            .update(
                &authority,
                now,
                None,
                Change::Publish(Attestation::sign(&bytes, &author).unwrap()),
                Some(&bytes),
            )
            .unwrap();
        (file, author.public_key())
    };
    let (draw, author) = install("draw");
    let (total, _) = install("counter");
    let invoke = |input: Option<&str>, offline: bool| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_ink"));
        cmd.args([
            "sandbox",
            "compose",
            "examples/composition/plan.json",
            "--bind",
            "total",
        ])
        .arg(&total)
        .args([
            "examples/packages/counter/host-policy.json",
            "--bind",
            "sample",
        ])
        .arg(&draw)
        .arg("examples/packages/draw/host-policy.json");
        if let Some(input) = input {
            cmd.args(["--input", input, "--state"]).arg(&state);
        }
        cmd.arg("--trust").arg(&trust).arg("--cache").arg(&cache);
        if offline {
            cmd.arg("--offline");
        } else {
            cmd.arg("--source").arg(&root);
        }
        cmd.output().unwrap()
    };
    let input = Some("examples/composition/inputs.json");
    let read = |input, offline| {
        let run = invoke(input, offline);
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        serde_json::from_slice::<Value>(&run.stdout).unwrap()
    };
    let report = read(None, false);
    assert!(!state.exists());
    assert_eq!(
        report["description"]["order"],
        serde_json::json!(["sample", "total"])
    );
    assert_eq!(
        report["provenance"]["sample"]["sequence"],
        report["provenance"]["total"]["sequence"]
    );
    assert_eq!(
        report["provenance"]["sample"]["release"]["publisher"],
        author
    );
    let first = read(input, false);
    let second = read(input, true);
    assert_eq!(second["receipt"]["stages"]["total"]["version"], 2);
    assert_eq!(
        second["receipt"]["outputs"]["total"]["value"],
        2 * first["receipt"]["outputs"]["total"]["value"]
            .as_u64()
            .unwrap()
    );
    let before = fs::read(&state).unwrap();
    let bad = temp.0.join("bad.json");
    fs::write(&bad, br#"{"seed":17,"seed":18,"slot":23}"#).unwrap();
    assert!(!invoke(bad.to_str(), true).status.success());
    assert_eq!(fs::read(&state).unwrap(), before);
    source
        .update(&authority, now, None, Change::RevokePublisher(author), None)
        .unwrap();
    for offline in [false, true] {
        let denied = invoke(input, offline);
        assert!(!denied.status.success());
        assert!(String::from_utf8_lossy(&denied.stderr).contains("revoked"));
        assert_eq!(fs::read(&state).unwrap(), before);
    }
}

#[test]
fn parallel_checks_reject_a_bad_author_signature_even_under_a_valid_catalog_signature() {
    let f = Fixture::new();
    let mut head = f.publish();
    let mut bytes = archive();
    for revision in 1..=5 {
        bytes.root.manifest.version.patch = revision;
        let data = serde_json::to_vec(&bytes).unwrap();
        head.catalog
            .releases
            .push(Attestation::sign(&data, &f.author).unwrap());
    }
    head.signature = f
        .authority
        .sign(&head.catalog.signing_bytes().unwrap())
        .unwrap();
    let mut trust = f.trust.clone();
    for workers in [1, 2, 4, 16] {
        trust.signature_workers = workers;
        let verified = head.clone().verify(&trust, START, None).unwrap();
        assert_eq!(verified.entries().count(), 6);
        let newest = verified.select(NAME, &VersionReq::STAR).unwrap();
        assert_eq!(newest.release.package.version.patch, 5);
        let mut damaged = head.clone();
        // Leave the selected newest package alone. A bad signature elsewhere
        // in the signed catalog must fail every worker configuration.
        damaged.catalog.releases[2].signature = head.catalog.releases[3].signature.clone();
        damaged.signature = f
            .authority
            .sign(&damaged.catalog.signing_bytes().unwrap())
            .unwrap();
        assert!(damaged.verify(&trust, START, None).is_err());
    }
    for invalid in [0, 17, 255] {
        trust.signature_workers = invalid;
        assert!(head.clone().verify(&trust, START, None).is_err());
    }
}

#[test]
fn structural_budgets_count_metadata_but_leave_source_text_intact() {
    let f = Fixture::new();
    let many_elements = br#"["", "#.iter().copied().cycle().take(4_000_000).collect::<Vec<_>>();
    assert!(Attestation::sign(&many_elements, &f.author)
        .unwrap_err()
        .contains("structure limit"));
    let mut a = archive();
    a.root
        .sources
        .get_mut("lib.ink")
        .unwrap()
        .push_str(&format!("// {}", "{{[,:\"\\".repeat(140_000)));
    let b = serde_json::to_vec(&a).unwrap();
    assert!(Attestation::sign(&b, &f.author).is_ok());
}

#[test]
fn vendor_is_explicit_atomic_and_usable_by_the_offline_package_resolver() {
    let f = Fixture::new();
    f.publish();
    let client = f.connect();
    let dir = f.temp.0.join("custom-dependency-folder");
    let receipt = client.vendor(NAME, &VersionReq::STAR, None, &dir).unwrap();
    assert_eq!(receipt.release, f.proof.release);
    assert_eq!(fs::read(dir.join(".ink-archive.inkpkg")).unwrap(), f.bytes);
    assert!(client.vendor(NAME, &VersionReq::STAR, None, &dir).is_err());
    let linked = packages::resolve("examples/packages/summary".as_ref(), Some(&dir)).unwrap();
    assert_eq!(
        linked.dependencies[NAME].pin().unwrap(),
        archive().root.pin().unwrap()
    );
    let dep = &linked.dependencies[NAME];
    assert_eq!(dep.sources, archive().root.sources);
    assert!(linked
        .compile(verified_language::modules::ModuleLimits::DEVELOPMENT)
        .is_ok());
    let mut reserved = archive();
    reserved
        .root
        .sources
        .insert("NUL.ink".into(), "module Reserved;".into());
    reserved.root.manifest.files.push("NUL.ink".into());
    reserved.root.manifest.version.patch = 1;
    let bytes = serde_json::to_vec(&reserved).unwrap();
    let proof = Attestation::sign(&bytes, &f.author).unwrap();
    f.source
        .update(
            &f.authority,
            START,
            None,
            Change::Publish(proof),
            Some(&bytes),
        )
        .unwrap();
    let bad = f.temp.0.join("incomplete");
    assert!(f
        .connect()
        .vendor(NAME, &VersionReq::STAR, None, &bad)
        .is_err());
    assert!(!bad.exists());
}

#[test]
fn rotation_requires_both_keys_exact_history_scope_and_local_limits() {
    let f = Fixture::new();
    let head = f.publish();
    let successor = KeyFile::generate(&f.temp.0.join("next")).unwrap();
    let other = KeyFile::generate(&f.temp.0.join("other")).unwrap();
    let rotate =
        |old: &KeyFile, new: &KeyFile, time| AuthorityRotation::issue(&head, old, new, time, TTL);
    assert!(rotate(&other, &successor, START).is_err());
    assert!(rotate(&f.authority, &f.authority, START).is_err());
    assert!(rotate(&f.authority, &successor, START - 1).is_err());
    let rotation = rotate(&f.authority, &successor, START + 1).unwrap();
    assert_eq!(
        AuthorityRotation::from_bytes(&rotation.to_bytes().unwrap()).unwrap(),
        rotation
    );
    assert!(AuthorityRotation::from_bytes(&vec![b'x'; MAX_CATALOG + 1]).is_err());
    let mut original = f.trust.clone();
    original.max_archive_bytes = 76543;
    original
        .blocked_archives
        .push(f.proof.release.sha256.clone());
    original.max_offline_age_seconds = Some(25);
    let (policy, verified) = rotation
        .verify(&original, START + 1, Some(&head), None)
        .unwrap();
    assert!(verified.verify_archive(&f.bytes).is_err());
    assert_eq!(policy.max_archive_bytes, original.max_archive_bytes);
    assert_eq!(policy.min_sequence, head.catalog.sequence + 1);
    assert_eq!(policy.max_offline_age_seconds, Some(25));
    assert_eq!(policy.retired_authorities, vec![f.authority.public_key()]);
    assert_eq!(policy.authority, successor.public_key());
    assert!(rotation.verify(&policy, START + 1, None, None).is_err());
    let back =
        AuthorityRotation::issue(&rotation.next, &successor, &f.authority, START + 2, TTL).unwrap();
    assert!(back.verify(&policy, START + 2, None, None).is_err());
    let mut wrong = original.clone();
    wrong.registry = "elsewhere".into();
    assert!(rotation.verify(&wrong, START + 2, None, None).is_err());
    let mut above = original.clone();
    above.min_sequence = policy.min_sequence;
    assert!(rotation.verify(&above, START + 2, None, None).is_err());
    assert!(rotation.verify(&original, START, None, None).is_err());
    assert!(rotation
        .verify(&original, START + 1 + TTL, None, None)
        .is_err());
    let newer = head
        .change(
            &f.authority,
            START + 1,
            TTL,
            Change::RevokeArchive(f.proof.release.sha256.clone()),
        )
        .unwrap();
    assert!(rotation
        .verify(&original, START + 1, Some(&newer), None)
        .is_err());
    for edit in 0..7 {
        let mut r = rotation.clone();
        match edit {
            0 => r.previous_signature = rotation.authorization.clone(),
            1 => r.authorization = rotation.previous_signature.clone(),
            2 => r.next.signature = rotation.authorization.clone(),
            3 => r.next.catalog.releases.clear(),
            4 => r.next.catalog.authority = other.public_key(),
            5 => r.previous_expires += 1,
            _ => r.next.catalog.sequence += 1,
        }
        assert!(r.verify(&original, START + 1, None, None).is_err());
    }
    let renewed = rotation
        .next
        .change(&successor, START + TTL + 4, TTL, Change::Renew)
        .unwrap();
    let (_, fresh) = rotation
        .verify(&original, START + TTL + 4, Some(&head), Some(&renewed))
        .unwrap();
    assert_eq!(fresh.snapshot(), &renewed);
}

#[test]
fn rotation_retires_live_and_cached_clients_but_preserves_cached_objects() {
    let f = Fixture::new();
    let head = f.publish();
    let previous = f.connect();
    let req = VersionReq::parse("*").unwrap();
    assert_eq!(previous.fetch(NAME, &req, None).unwrap().0, f.bytes);
    let successor = KeyFile::generate(&f.temp.0.join("next")).unwrap();
    let output = f.temp.0.join("transition");
    let cache = f.temp.0.join("cache");
    let rotation = f
        .source
        .rotate(&f.authority, &successor, START + 1, None, &output)
        .unwrap();
    assert_eq!(
        rotation.next.to_bytes().unwrap(),
        f.source.catalog().unwrap().unwrap()
    );
    assert_eq!(
        AuthorityRotation::from_bytes(&fs::read(&output).unwrap()).unwrap(),
        rotation
    );
    assert!(Client::connect(Some(&f.source), &f.trust, &cache, START + 1).is_err());
    let adopt = || adopt_rotation(&f.trust, &cache, START + 1, &rotation, None);
    let trust = adopt().unwrap();
    assert_eq!(adopt().unwrap(), trust);
    assert!(previous.verify_archive(&f.bytes).is_err());
    assert!(Client::connect(None, &f.trust, &cache, START + 1).is_err());
    assert!(refresh_checkpoint(&f.trust, &cache, START + 1, &head.to_bytes().unwrap()).is_err());
    let offline = Client::connect(None, &trust, &cache, START + 2).unwrap();
    assert_eq!(offline.fetch(NAME, &req, None).unwrap().0, f.bytes);
    let denied = f
        .source
        .update(
            &successor,
            START + 3,
            None,
            Change::RevokePublisher(f.author.public_key()),
            None,
        )
        .unwrap();
    let refreshed =
        refresh_checkpoint(&trust, &cache, START + 3, &denied.to_bytes().unwrap()).unwrap();
    assert!(refreshed.verify_archive(&f.bytes).is_err());
    assert!(offline.fetch(NAME, &req, None).is_err());
    assert!(Client::connect(None, &trust, &cache, START + 4)
        .unwrap()
        .fetch(NAME, &req, None)
        .is_err());
    assert!(adopt_rotation(&f.trust, &cache, START + 5, &rotation, None).is_err());
    assert!(f
        .source
        .update(&f.authority, START + 6, None, Change::Renew, None)
        .is_err());
}

#[test]
fn offline_age_is_independent_and_successful_observations_resist_clock_rewind() {
    let mut f = Fixture::new();
    f.publish();
    let cache = f.temp.0.join("cache");
    f.trust.max_offline_age_seconds = Some(10);
    let online = Client::connect(Some(&f.source), &f.trust, &cache, START + 3).unwrap();
    assert!(online.ensure_fresh(START + 10).is_ok());
    assert!(Client::connect(None, &f.trust, &cache, START + 2).is_err());
    let cached = Client::connect(None, &f.trust, &cache, START + 9).unwrap();
    assert!(cached.ensure_fresh(START + 10).is_err());
    assert!(Client::connect(None, &f.trust, &cache, START + 10).is_err());
    assert!(Client::connect(Some(&f.source), &f.trust, &cache, START + 10).is_ok());
    f.trust.max_offline_age_seconds = Some(0);
    assert!(Client::connect(None, &f.trust, &cache, START + 11).is_err());
    assert!(Client::connect(Some(&f.source), &f.trust, &cache, START + 11).is_ok());
}

#[path = "package_registry/data.rs"]
mod data_packs;
