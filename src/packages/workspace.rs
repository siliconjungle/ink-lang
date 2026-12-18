//! Host-only local registry. Resolution is explicit and bounded. Locked mode
//! reads just the pinned source trees and never consults a network service.
use super::*;
use serde::de::DeserializeOwned;
use std::{
    fs,
    io::{Read, Write},
    sync::atomic::{AtomicU64, Ordering},
};

const METADATA: usize = 2_000_000;
static SERIAL: AtomicU64 = AtomicU64::new(0);
fn temporary(directory: &Path) -> PathBuf {
    directory.join(format!(
        ".ink-tmp-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ))
}
fn read(path: &Path, max: usize) -> LangResult<Vec<u8>> {
    if !path
        .symlink_metadata()
        .map_err(|e| format!("{}: {e}", path.display()))?
        .file_type()
        .is_file()
    {
        return Err(format!("{}: expected a regular file", path.display()));
    }
    let mut bytes = vec![];
    fs::File::open(path)
        .and_then(|f| f.take(max as u64 + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.len() > max {
        return Err(format!("{}: package byte limit", path.display()));
    }
    Ok(bytes)
}
fn decode<T: DeserializeOwned>(p: &Path, max: usize) -> LangResult<T> {
    serde_json::from_slice(&read(p, max)?).map_err(|e| format!("{}: {e}", p.display()))
}
fn dir(path: &Path) -> LangResult<()> {
    if path
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_dir())
    {
        Ok(())
    } else {
        Err(format!(
            "{}: expected a directory without symlinks",
            path.display()
        ))
    }
}
fn package_dir(registry: &Path, name: &str, v: &Version) -> LangResult<PathBuf> {
    if !valid_name(name) || !v.build.is_empty() {
        return Err("invalid registry key".into());
    }
    dir(registry)?;
    let owner = registry.join(name);
    dir(&owner)?;
    let package = owner.join(v.to_string());
    dir(&package)?;
    Ok(package)
}
fn manifest(root: &Path) -> LangResult<Manifest> {
    dir(root)?;
    let m: Manifest = decode(&root.join("ink.json"), METADATA)?;
    m.validate()?;
    Ok(m)
}
fn capture(root: &Path, m: Manifest, remaining: &mut usize) -> LangResult<Unit> {
    let mut sources = BTreeMap::new();
    for file in &m.files {
        let mut current = root.to_owned();
        let mut parts = file.split('/').peekable();
        while let Some(part) = parts.next() {
            current.push(part);
            if parts.peek().is_some() {
                dir(&current)?;
            }
        }
        let bytes = read(
            &current,
            (*remaining).min(ModuleLimits::DEVELOPMENT.file_bytes),
        )?;
        *remaining -= bytes.len();
        sources.insert(
            file.clone(),
            String::from_utf8(bytes).map_err(|_| format!("{file} is not UTF-8"))?,
        );
    }
    Ok(Unit {
        manifest: m,
        sources,
    })
}
fn registry_path(root: &Path, registry: Option<&Path>) -> PathBuf {
    registry
        .map(Path::to_owned)
        .unwrap_or_else(|| root.join("vendor"))
}
fn root_path(path: &Path) -> &Path {
    if path.file_name().is_some_and(|s| s == "ink.json") {
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
    } else {
        path
    }
}

/// Resolve one version per package, highest version first. Backtrack when a
/// later dependency contradicts an earlier choice. No silent lock updates.
pub fn resolve(path: &Path, registry: Option<&Path>) -> LangResult<Archive> {
    let root = root_path(path);
    let m = manifest(root)?;
    let registry = registry_path(root, registry);
    fn solve(
        root: &Manifest,
        registry: &Path,
        selected: &mut BTreeMap<String, Manifest>,
        budget: &mut usize,
    ) -> LangResult<bool> {
        let mut wanted = BTreeMap::<String, Vec<VersionReq>>::new();
        for m in std::iter::once(root).chain(selected.values()) {
            for req in m.dependencies.values() {
                if req.name == root.name {
                    return Ok(false);
                }
                if let Some(chosen) = selected.get(&req.name) {
                    if !req.version.matches(&chosen.version) {
                        return Ok(false);
                    }
                } else {
                    wanted
                        .entry(req.name.clone())
                        .or_default()
                        .push(req.version.clone());
                }
            }
        }
        let Some((key, constraints)) = wanted.pop_first() else {
            // A cycle may disappear by selecting an earlier compatible release.
            let mut ready = BTreeSet::new();
            for _ in 0..selected.len() {
                let before = ready.len();
                for (k, m) in selected.iter() {
                    if m.dependencies.values().all(|req| ready.contains(&req.name)) {
                        ready.insert(k.clone());
                    }
                }
                if before == ready.len() {
                    break;
                }
            }
            return Ok(ready.len() == selected.len());
        };
        if selected.len() >= MAX_PACKAGES {
            return Ok(false);
        }
        let owner = registry.join(&key);
        if !owner.exists() {
            return Ok(false);
        }
        dir(registry)?;
        dir(&owner)?;
        let mut versions = BTreeSet::new();
        for item in fs::read_dir(owner).map_err(|e| e.to_string())? {
            *budget = budget
                .checked_sub(1)
                .ok_or("package resolution work limit")?;
            let name = item.map_err(|e| e.to_string())?.file_name();
            if let Some(v) = name.to_str().and_then(|n| Version::parse(n).ok()) {
                if v.build.is_empty() && constraints.iter().all(|r| r.matches(&v)) {
                    versions.insert(v);
                }
            }
        }
        for v in versions.into_iter().rev() {
            let m = manifest(&package_dir(registry, &key, &v)?)?;
            if m.name != key || m.version != v {
                return Err(format!("{key} {v}: registry identity mismatch"));
            }
            selected.insert(key.clone(), m);
            if solve(root, registry, selected, budget)? {
                return Ok(true);
            }
            selected.remove(&key);
        }
        Ok(false)
    }
    let mut selected = BTreeMap::new();
    if !solve(&m, &registry, &mut selected, &mut 8192)? {
        return Err(format!(
            "{}: missing or incompatible local dependencies, or a dependency cycle in {}",
            m.name,
            registry.display()
        ));
    }
    let mut remaining = ModuleLimits::DEVELOPMENT.total_bytes;
    let root = capture(root, m, &mut remaining)?;
    let dependencies = selected
        .into_iter()
        .map(|(name, m)| {
            let dir = package_dir(&registry, &name, &m.version)?;
            Ok((name, capture(&dir, m, &mut remaining)?))
        })
        .collect::<LangResult<_>>()?;
    let a = Archive::new(root, dependencies)?;
    a.validate(ModuleLimits::default())?;
    Ok(a)
}

pub fn open(path: &Path, registry: Option<&Path>) -> LangResult<Archive> {
    let limits = ModuleLimits::DEVELOPMENT;
    let a = if path.extension().is_some_and(|s| s == "inkpkg") {
        decode(path, limits.total_bytes * 2)?
    } else {
        let root = root_path(path);
        let registry = registry_path(root, registry);
        let mut remaining = limits.total_bytes;
        let unit = capture(root, manifest(root)?, &mut remaining)?;
        let lock: Lock = decode(&root.join("ink.lock"), METADATA)?;
        if lock.packages.len() > MAX_PACKAGES {
            return Err("too many locked dependencies".into());
        }
        let mut dependencies = BTreeMap::new();
        for (name, pin) in &lock.packages {
            let dir = package_dir(&registry, name, &pin.version)?;
            let unit = capture(&dir, manifest(&dir)?, &mut remaining)?;
            dependencies.insert(name.clone(), unit);
        }
        Archive {
            format: FORMAT,
            root: unit,
            dependencies,
            lock,
        }
    };
    a.validate(limits)?;
    Ok(a)
}

fn write_json(path: &Path, value: &impl Serialize) -> LangResult<()> {
    let mut bytes = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    let stage = temporary(path.parent().unwrap_or(Path::new(".")));
    let mut f = fs::File::create_new(&stage).map_err(|e| e.to_string())?;
    let result = f
        .write_all(&bytes)
        .and_then(|()| f.sync_all())
        .and_then(|()| fs::rename(&stage, path));
    if result.is_err() {
        let _ = fs::remove_file(stage);
    }
    result.map_err(|e| format!("{}: {e}", path.display()))
}

pub fn publish(a: &Archive, registry: &Path) -> LangResult<PathBuf> {
    let (_, interfaces) = a.compile(ModuleLimits::default())?;
    let m = &a.root.manifest;
    fs::create_dir_all(registry).map_err(|e| e.to_string())?;
    dir(registry)?;
    let owner = registry.join(&m.name);
    if !owner.exists() {
        fs::create_dir(&owner).map_err(|e| e.to_string())?;
    }
    dir(&owner)?;
    let dest = owner.join(m.version.to_string());
    if dest.try_exists().map_err(|e| e.to_string())? {
        return Err("published version already exists".into());
    }
    let stage = temporary(&owner);
    fs::create_dir(&stage).map_err(|e| e.to_string())?;
    let result = (|| -> LangResult<()> {
        write_json(&stage.join("ink.json"), m)?;
        write_json(&stage.join("ink.lock"), &a.lock)?;
        write_json(&stage.join("api.inki"), &interfaces[&m.name])?;
        write_json(&stage.join("package.inkpkg"), a)?;
        for (file, text) in &a.root.sources {
            let target = stage.join(file);
            fs::create_dir_all(target.parent().unwrap())
                .and_then(|()| fs::write(target, text))
                .map_err(|e| e.to_string())?;
        }
        fs::rename(&stage, &dest).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&stage);
    }
    result.map(|()| dest)
}

pub fn command(args: &[String]) -> LangResult<()> {
    let usage="ink package lock|check|api|pack|publish DIR [--registry DIR] [-o FILE] | compare OLD.inki NEW.inki";
    let op = args.first().ok_or(usage)?.as_str();
    let path = Path::new(args.get(1).ok_or(usage)?);
    if op == "compare" && args.len() == 3 {
        let r = compare(
            &decode(path, 16_000_000)?,
            &decode(Path::new(&args[2]), 16_000_000)?,
        )?;
        println!("{}", serde_json::to_string_pretty(&r).unwrap());
        return if r.compatible {
            Ok(())
        } else {
            Err("incompatible package interface".into())
        };
    }
    let (mut registry, mut output) = (None, None);
    for flag in args[2..].chunks(2) {
        let value = Path::new(flag.get(1).ok_or(usage)?);
        match flag[0].as_str() {
            "--registry" if registry.is_none() => registry = Some(value),
            "-o" if output.is_none() && matches!(op, "pack" | "api") => output = Some(value),
            _ => return Err(usage.into()),
        }
    }
    if !matches!(op, "lock" | "publish" | "api" | "check" | "pack") {
        return Err(usage.into());
    }
    let a = if op == "lock" {
        resolve(path, registry)?
    } else {
        open(path, registry)?
    };
    if op == "publish" {
        let dest = publish(&a, registry.ok_or("publish requires --registry DIR")?)?;
        println!(
            "{}",
            serde_json::json!({"directory":dest,"sha256":a.identity()?})
        );
        return Ok(());
    }
    let (_, interfaces) = a.compile(ModuleLimits::default())?;
    let api = &interfaces[&a.root.manifest.name];
    match op {
        "lock" => write_json(&root_path(path).join("ink.lock"), &a.lock)?,
        "api" => match output {
            None => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(api).map_err(|e| e.to_string())?
                );
                return Ok(());
            }
            Some(out) => write_json(out, api)?,
        },
        "pack" => write_json(output.ok_or("pack requires -o FILE.inkpkg")?, &a)?,
        "check" => {}
        _ => return Err(usage.into()),
    }
    println!(
        "{}",
        serde_json::json!({"name":api.name,"version":api.version,"api_sha256":api.api_sha256,
        "archive_sha256":a.identity()?,"packages":interfaces.len()})
    );
    Ok(())
}
