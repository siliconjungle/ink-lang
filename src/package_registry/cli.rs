//! Operator commands never discover a registry, credentials or trust roots.
//! Readers must select a source or explicitly request a fresh offline checkpoint.
use super::*;
use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
#[cfg(feature = "registry-http")]
use zeroize::Zeroizing;
const HELP: &str = r#"ink registry keygen KEY | public KEY
ink registry init DIR --id ID --root KEY -o TRUST [--ttl SECONDS]
ink registry grant DIR PACKAGE PUBLIC_KEY --root KEY [--ttl SECONDS]
ink registry pack-data HOST.inki POLICY.json VERSION ITEMS.json -o PACK
ink registry load-data HOST.inki POLICY.json PACK ACCESS [--sha256 DIGEST] [-o DOCUMENT]
ink registry sign ARCHIVE --key KEY -o ATTESTATION
ink registry review DIR ARCHIVE --signature ATTESTATION --authority PUBLIC_KEY [--ttl SECONDS]
ink registry publish DIR ARCHIVE --signature ATTESTATION --root KEY [--ttl SECONDS] [--if-head SHA256]
ink registry revoke DIR publisher PUBLIC_KEY --root KEY [--ttl SECONDS]
ink registry revoke DIR archive SHA256 --root KEY [--ttl SECONDS]
ink registry renew DIR --root KEY [--ttl SECONDS]
ink registry rotate DIR --root KEY --new-root SUCCESSOR -o ROTATION [--ttl SECONDS]
ink registry adopt ROTATION --trust FILE --cache DIR -o NEW_TRUST [--head CATALOG]
ink registry refresh CATALOG --trust FILE --cache DIR
ink registry list [SEARCH] ACCESS
ink registry fetch PACKAGE SEMVER ACCESS [--sha256 DIGEST] -o ARCHIVE
ink registry vendor PACKAGE SEMVER ACCESS [--sha256 DIGEST] -o FRESH_DIR
ink registry verify ARCHIVE ACCESS
ink registry mirror DESTINATION ACCESS [--to-token-env NAME]
ACCESS = --trust FILE --cache DIR (--source DIR_OR_URL [--token-env NAME] | --offline)"#;

fn now() -> LangResult<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .map_err(|_| "system clock before epoch".into())
}
fn show(v: impl Serialize) -> LangResult<()> {
    println!(
        "{}",
        serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?
    );
    Ok(())
}
type Flags<'a> = BTreeMap<&'a str, &'a str>;
fn flags<'a>(args: &'a [String], extra: &[&str]) -> LangResult<Flags<'a>> {
    let mut result = BTreeMap::new();
    let mut it = args.iter().map(String::as_str);
    while let Some(k) = it.next() {
        if !extra.contains(&k) {
            return Err(HELP.into());
        }
        let v = if k == "--offline" {
            ""
        } else {
            it.next()
                .filter(|v| !v.is_empty() && !v.starts_with("--"))
                .ok_or(HELP)?
        };
        if result.insert(k, v).is_some() {
            return Err("repeated registry option".into());
        }
    }
    Ok(result)
}
fn path<'a>(options: &Flags<'a>, name: &str) -> LangResult<&'a Path> {
    Ok(Path::new(options.get(name).copied().ok_or(HELP)?))
}
fn lifetime(options: &Flags<'_>) -> LangResult<Option<u64>> {
    options
        .get("--ttl")
        .map(|v| {
            v.parse::<u64>()
                .ok()
                .filter(|s| *s > 0)
                .ok_or_else(|| "invalid catalog lifetime".into())
        })
        .transpose()
}
fn is_http(s: &str) -> bool {
    s.starts_with("https://") || s.starts_with("http://")
}
#[cfg(not(feature = "registry-http"))]
fn remote(_: &str, _: Option<&&str>) -> LangResult<Box<dyn Target>> {
    Err("HTTP transport disabled, use a directory or build with registry-http".into())
}
#[cfg(feature = "registry-http")]
fn remote(url: &str, env_name: Option<&&str>) -> LangResult<Box<dyn Target>> {
    let token = env_name
        .map(|name| {
            if name.len() > 128
                || name.is_empty()
                || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            {
                return Err("invalid bearer environment variable");
            }
            std::env::var(name)
                .map(Zeroizing::new)
                .map_err(|_| "missing bearer token")
        })
        .transpose()?;
    Ok(Box::new(Http::new(
        url,
        token.as_ref().map(|t| t.as_str()),
    )?))
}
fn access<'a>(args: &'a [String], extra: &[&str]) -> LangResult<Flags<'a>> {
    let mut allowed = vec!["--source", "--trust", "--cache", "--offline", "--token-env"];
    allowed.extend_from_slice(extra);
    let f = flags(args, &allowed)?;
    if f.contains_key("--source") == f.contains_key("--offline") {
        return Err("choose --source or --offline".into());
    }
    if f.contains_key("--token-env") && !f.get("--source").is_some_and(|s| is_http(s)) {
        return Err("source credentials require an HTTPS source".into());
    }
    Ok(f)
}
fn client<T>(options: &Flags<'_>, run: impl FnOnce(&Client<'_>) -> LangResult<T>) -> LangResult<T> {
    let trust: Trust = decode(&local::read(path(options, "--trust")?, 1 << 20)?, 1 << 20)?;
    trust.validate()?;
    let cache = path(options, "--cache")?;
    let source: Option<Box<dyn Source>> = match options.get("--source") {
        None => None,
        Some(s) if is_http(s) => Some(remote(s, options.get("--token-env"))?),
        Some(s) if s.contains("://") => {
            return Err("unknown source transport, use a directory or HTTPS".into())
        }
        Some(s) => Some(Box::new(Directory::open(Path::new(s))?)),
    };
    let c = Client::connect(source.as_deref(), &trust, cache, now()?)?;
    c.check_clock(now()?)?;
    run(&c)
}

/// A sandbox call verifies the exact same in-memory slice that is subsequently
/// passed to the isolated compiler. Never re-open a path after checking it.
pub(crate) fn gate(args: &[String], archive: &[u8]) -> LangResult<Option<Receipt>> {
    if args.is_empty() {
        return Ok(None);
    }
    let f = access(args, &[])?;
    client(&f, |c| c.verify_archive(archive).map(Some))
}
/// Check the entire set against one verified catalog revision. Only the host
/// supplies the source options. No package participates in transport selection.
pub(crate) fn gate_batch<'a>(
    args: &[String],
    archives: impl Iterator<Item = (&'a String, &'a [u8])>,
) -> LangResult<Option<std::collections::BTreeMap<String, Receipt>>> {
    if args.is_empty() {
        return Ok(None);
    }
    let f = access(args, &[])?;
    client(&f, |c| {
        let mut receipts = std::collections::BTreeMap::new();
        for (id, bytes) in archives {
            let receipt = c.verify_archive(bytes).map_err(|e| format!("{id}: {e}"))?;
            receipts.insert(id.clone(), receipt);
        }
        c.check_clock(now()?)?;
        Ok(Some(receipts))
    })
}
fn operator(op: &str, args: &[String]) -> LangResult<()> {
    let (dir, rest) = args.split_first().ok_or(HELP)?;
    let root = Path::new(dir);
    let (change, archive, options) = match op {
        "init" => {
            let f = flags(rest, &["--id", "--root", "--ttl", "-o"])?;
            let operator = KeyFile::open(path(&f, "--root")?)?;
            let id = f.get("--id").ok_or(HELP)?;
            let out = path(&f, "-o")?;
            if out.try_exists().map_err(|e| e.to_string())? || out.starts_with(root) {
                return Err("choose a fresh trust file outside the registry".into());
            }
            let trust = Directory::initialize(
                root,
                id.to_string(),
                &operator,
                now()?,
                lifetime(&f)?.unwrap_or(86400),
            )?;
            local::write(
                out,
                &serde_json::to_vec_pretty(&trust).map_err(|e| e.to_string())?,
                false,
            )?;
            return show(trust);
        }
        "grant" => {
            let [package, publisher, tail @ ..] = rest else {
                return Err(HELP.into());
            };
            (
                Change::Grant(Grant {
                    package: package.clone(),
                    publisher: publisher.clone(),
                }),
                None,
                flags(tail, &["--root", "--ttl"])?,
            )
        }
        "publish" => {
            let [file, tail @ ..] = rest else {
                return Err(HELP.into());
            };
            let f = flags(tail, &["--root", "--ttl", "--signature", "--if-head"])?;
            let proof =
                Attestation::from_bytes(&local::read(path(&f, "--signature")?, MAX_ATTESTATION)?)?;
            let bytes = local::read(Path::new(file), MAX_ARCHIVE)?;
            (Change::Publish(proof), Some(bytes), f)
        }
        "revoke" => {
            let [kind, id, tail @ ..] = rest else {
                return Err(HELP.into());
            };
            let change = match kind.as_str() {
                "publisher" => Change::RevokePublisher(id.clone()),
                "archive" => Change::RevokeArchive(id.clone()),
                _ => return Err(HELP.into()),
            };
            (change, None, flags(tail, &["--root", "--ttl"])?)
        }
        "renew" => (Change::Renew, None, flags(rest, &["--root", "--ttl"])?),
        _ => return Err(HELP.into()),
    };
    let signer = KeyFile::open(path(&options, "--root")?)?;
    let head = Directory::open(root)?.update_if(
        &signer,
        now()?,
        lifetime(&options)?,
        change,
        archive.as_deref(),
        options.get("--if-head").copied(),
    )?;
    let c = &head.catalog;
    show(
        serde_json::json!({"registry":c.registry,"sequence":c.sequence,"expires":c.expires,
        "releases":c.releases.len(),"revoked_publishers":c.revoked_publishers.len(),"revoked_archives":c.revoked_archives.len()}),
    )
}
fn profile(api: &str, policy: &str) -> LangResult<data::Profile> {
    data::Profile::from_interface(
        &local::read(Path::new(policy), 1 << 20)?,
        &local::read(Path::new(api), MAX_CATALOG)?,
    )
}

pub fn command(args: &[String]) -> LangResult<()> {
    let Some((op, args)) = args.split_first() else {
        return Err(HELP.into());
    };
    match (op.as_str(), args) {
        ("help" | "--help", []) => {
            println!("{HELP}");
            Ok(())
        }
        ("rotate", [dir, tail @ ..]) => {
            let f = flags(tail, &["--root", "--new-root", "--ttl", "-o"])?;
            let current = KeyFile::open(path(&f, "--root")?)?;
            let next = KeyFile::open(path(&f, "--new-root")?)?;
            let rotated = Directory::open(Path::new(dir))?.rotate(
                &current,
                &next,
                now()?,
                lifetime(&f)?,
                path(&f, "-o")?,
            )?;
            show(serde_json::json!({"registry":rotated.next.catalog.registry,
                "authority":rotated.next.catalog.authority,"sequence":rotated.next.catalog.sequence}))
        }
        ("adopt", [file, tail @ ..]) => {
            let f = flags(tail, &["--trust", "--cache", "--head", "-o"])?;
            let output = path(&f, "-o")?;
            if output.try_exists().map_err(|e| e.to_string())? {
                return Err("choose a fresh file for the rotated trust policy".into());
            }
            let trust: Trust = decode(&local::read(path(&f, "--trust")?, 1 << 20)?, 1 << 20)?;
            let rotation =
                AuthorityRotation::from_bytes(&local::read(Path::new(file), MAX_CATALOG)?)?;
            let head = f
                .get("--head")
                .map(|p| SignedCatalog::from_bytes(&local::read(Path::new(p), MAX_CATALOG)?))
                .transpose()?;
            let policy = adopt_rotation(
                &trust,
                path(&f, "--cache")?,
                now()?,
                &rotation,
                head.as_ref(),
            )?;
            local::write(
                output,
                &serde_json::to_vec(&policy).map_err(|e| e.to_string())?,
                false,
            )?;
            show(policy)
        }
        ("refresh", [file, tail @ ..]) => {
            let f = flags(tail, &["--trust", "--cache"])?;
            let trust: Trust = decode(&local::read(path(&f, "--trust")?, 1 << 20)?, 1 << 20)?;
            let bytes = local::read(Path::new(file), MAX_CATALOG)?;
            let verified = refresh_checkpoint(&trust, path(&f, "--cache")?, now()?, &bytes)?;
            let c = &verified.snapshot().catalog;
            show(
                serde_json::json!({"registry":c.registry,"sequence":c.sequence,
                "expires":c.expires,"revoked_publishers":c.revoked_publishers.len(),
                "revoked_archives":c.revoked_archives.len()}),
            )
        }

        ("keygen", [file]) => {
            println!("{}", KeyFile::generate(Path::new(file))?.public_key());
            Ok(())
        }
        ("public", [file]) => {
            println!("{}", KeyFile::open(Path::new(file))?.public_key());
            Ok(())
        }
        ("init" | "grant" | "publish" | "revoke" | "renew", args) => operator(op, args),
        ("sign", [file, tail @ ..]) => {
            let f = flags(tail, &["--key", "-o"])?;
            let bytes = local::read(Path::new(file), MAX_ARCHIVE)?;
            let proof = Attestation::sign(&bytes, &KeyFile::open(path(&f, "--key")?)?)?;
            local::write(
                path(&f, "-o")?,
                &serde_json::to_vec(&proof).map_err(|e| e.to_string())?,
                false,
            )?;
            show(proof)
        }
        ("review", [dir, file, tail @ ..]) => {
            let f = flags(tail, &["--signature", "--authority", "--ttl"])?;
            let authority = f.get("--authority").ok_or(HELP)?;
            let proof =
                Attestation::from_bytes(&local::read(path(&f, "--signature")?, MAX_ATTESTATION)?)?;
            let archive = local::read(Path::new(file), MAX_ARCHIVE)?;
            let head = Directory::open(Path::new(dir))?
                .catalog()?
                .ok_or("missing signed catalog")?;
            let prior = SignedCatalog::from_bytes(&head)?;
            let c = &prior.catalog;
            let ttl = lifetime(&f)?.unwrap_or(c.expires.saturating_sub(c.issued));
            prior.review_publication(authority, now()?, ttl, &proof, &archive)?;
            show(serde_json::json!({
                "registry":c.registry,"authority":c.authority,"sequence":c.sequence,
                "head_sha256":fingerprint(&head),"release":proof.release,"ttl":ttl
            }))
        }
        ("pack-data", [api, policy, version, items, tail @ ..]) => {
            let f = flags(tail, &["-o"])?;
            let out = path(&f, "-o")?;
            let profile = profile(api, policy)?;
            let version = Version::parse(version).map_err(|e| e.to_string())?;
            let items = decode(&local::read(Path::new(items), MAX_ARCHIVE)?, MAX_ARCHIVE)?;
            let bytes = profile.pack(version, items)?;
            local::write(out, &bytes, false)?;
            show(
                serde_json::json!({"format":data::RELEASE,"sha256":fingerprint(&bytes),"bytes":bytes.len()}),
            )
        }
        ("load-data", [api, policy, file, tail @ ..]) => {
            let f = access(tail, &["--sha256", "-o"])?;
            let profile = profile(api, policy)?;
            let bytes = local::read(Path::new(file), profile.max_bytes())?;
            client(&f, |c| {
                let verified = c.load_data(&profile, &bytes, f.get("--sha256").copied())?;
                c.ensure_fresh(now()?)?;
                if let Some(out) = f.get("-o") {
                    local::write(Path::new(out), &verified.document.encode()?, false)?;
                }
                show(serde_json::json!({"receipt": verified.receipt,"items":verified.items}))
            })
        }
        ("verify", [file, tail @ ..]) => {
            let f = access(tail, &[])?;
            let bytes = local::read(Path::new(file), MAX_ARCHIVE)?;
            client(&f, |c| show(c.verify_object(&bytes)?))
        }
        ("list", args) => {
            let (query, tail) = match args {
                [needle, rest @ ..] if !needle.starts_with('-') => (needle.as_str(), rest),
                _ => ("", args),
            };
            let f = access(tail, &[])?;
            client(&f, |c| {
                let catalog = &c.catalog().snapshot().catalog;
                let releases: Vec<_> = c
                    .catalog()
                    .entries()
                    .filter(|a| a.release.package.name.contains(query))
                    .map(|a| &a.release)
                    .collect();
                show(
                    serde_json::json!({"registry":catalog.registry,"sequence":catalog.sequence,"expires":catalog.expires,"releases":releases}),
                )
            })
        }
        ("fetch" | "vendor", [name, req, tail @ ..]) => {
            let version = VersionReq::parse(req).map_err(|e| e.to_string())?;
            let f = access(tail, &["--sha256", "-o"])?;
            let output = path(&f, "-o")?;
            client(&f, |c| {
                let pin = f.get("--sha256").copied();
                if op == "vendor" {
                    return show(c.vendor(name, &version, pin, output)?);
                }
                let (bytes, receipt) = c.fetch_object(name, &version, pin)?;
                c.check_clock(now()?)?;
                local::write(output, &bytes, false)?;
                show(receipt)
            })
        }
        ("mirror", [destination, tail @ ..]) => {
            let f = access(tail, &["--to-token-env"])?;
            client(&f, |c| {
                let target: Box<dyn Target> = if is_http(destination) {
                    remote(destination, f.get("--to-token-env"))?
                } else {
                    if f.contains_key("--to-token-env") || destination.contains("://") {
                        return Err("choose an HTTPS destination or a directory".into());
                    }
                    Box::new(Directory::create(Path::new(destination))?)
                };
                let copied = mirror(c, target.as_ref())?;
                show(
                    serde_json::json!({"active_objects":copied,"sequence":c.catalog().snapshot().catalog.sequence}),
                )
            })
        }
        _ => Err(HELP.into()),
    }
}
