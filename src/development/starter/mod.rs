//! Local, dependency-free starting point for an extension. No registry,
//! signing key, host policy or outside executable participates in creation.
use super::*;
use crate::packages::{self, Archive, Manifest, Unit};
use std::io::Write;

const LIBRARY: &str = include_str!("lib.ink");
const TESTS: &str = include_str!("palette.test.ink");
const README: &str = include_str!("README.md");

fn document(value: &impl serde::Serialize) -> LangResult<String> {
    let mut text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    text.push('\n');
    Ok(text)
}

pub(super) fn create(args: &[String]) -> LangResult<Value> {
    let (name, directory) = match args {
        [name] => (name, Path::new(name)),
        [name, flag, path] if flag == "-o" => (name, Path::new(path)),
        _ => return Err("ink new NAME [-o DIRECTORY]".into()),
    };
    if !packages::valid_name(name) {
        return Err("Use a lowercase package name such as demo.palette (up to 96 characters). Each dot-separated part must start with a letter or underscore and may also contain digits.".into());
    }
    if directory.file_name().is_none()
        || directory.file_name().is_some_and(|n| n == "ink.json")
        || directory
            .extension()
            .is_some_and(|e| e == "inkpkg" || e == "inki")
    {
        return Err(
            "Choose a new directory with -o DIRECTORY. Avoid the manifest and package file names."
                .into(),
        );
    }
    let entry = "lib.ink";
    let unit = Unit {
        manifest: Manifest {
            format: packages::FORMAT,
            name: name.clone(),
            version: semver::Version::new(1, 0, 0),
            entry: entry.into(),
            exports: vec!["shade".into()],
            files: vec![entry.into()],
            dependencies: Default::default(),
            schemas: Default::default(),
        },
        sources: [(entry.to_owned(), LIBRARY.to_owned())].into(),
    };
    // Check the exact starter in memory before touching the destination.
    // This is trusted embedded source. The host still inspects the archive.
    let archive = Archive::new(unit, Default::default())?;
    archive.compile(modules::ModuleLimits::RESTRICTED)?;
    let arguments = json!([42, 15, [5, 3, 2]]);
    let files = [
        (entry, LIBRARY.to_owned()),
        ("palette.test.ink", TESTS.to_owned()),
        ("arguments.json", document(&arguments)?),
        (
            "calls.json",
            document(&json!([{"entry":"shade","arguments":arguments}]))?,
        ),
        ("README.md", README.to_owned()),
        ("ink.lock", document(&archive.lock)?),
        ("ink.json", document(&archive.root.manifest)?),
    ];
    // Reserve a new leaf atomically. Never enter an existing directory, even
    // an empty one or a symlink. Install the manifest last so a partial write
    // cannot be mistaken for a completed package. Never remove user files.
    fs::create_dir(directory).map_err(|e| format!("cannot create {}: {e}", directory.display()))?;
    for (file, text) in &files {
        let path = directory.join(file);
        fs::File::create_new(&path)
            .and_then(|mut f| f.write_all(text.as_bytes()))
            .map_err(|e| {
                format!(
                    "incomplete starter, could not write {}: {e}",
                    path.display()
                )
            })?;
    }
    Ok(json!({
        "format":1, "name":name, "directory":directory,
        "files":files.map(|(file,_)| file),
        "next":[["ink","test","."],["ink","run",entry,"shade","arguments.json"]]
    }))
}
