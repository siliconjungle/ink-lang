//! Trusted local development tools. Package execution for players is a
//! distinct, fail-closed path in the sandbox module.
use crate::{modules, LangResult};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};
pub mod index;
pub mod live;
mod lsp;
pub mod maps;
mod signatures;
mod starter;
mod targets;
mod tests;

pub const COMMANDS: &[&str] = &[
    "new",
    "guide",
    "lsp",
    "reference",
    "examples",
    "dev",
    "debug",
    "test",
    "targets",
];
pub const HELP: &str = "ink new NAME [-o DIRECTORY]
ink guide [SEARCH]
ink check SOURCE --json
ink dev SOURCE [--stdio]
ink debug SOURCE ENTRY JSON_ARGUMENT_ARRAY [--limit EXPRESSIONS]
ink lsp [--stdio]
ink reference [SEARCH] [--package DIRECTORY_OR_ARCHIVE_OR_INTERFACE]
ink examples [SEARCH]
ink test [FILE_OR_DIR] [--list] [--seed N | --seeds FIRST:END | --replay TOKEN]
ink targets SOURCE
ink build SOURCE --target TARGET -o OUTPUT [--source-map]";

/// Preserve the structured prefix emitted by the module loader. Colons in a
/// Windows drive, source name or std: selector are ordinary path characters.
pub fn diagnostic(error: &str, root: Option<&Path>) -> Value {
    let first = error.lines().next().unwrap_or(error);
    let mut path = root.map(|p| p.to_string_lossy().into_owned());
    let (mut line, mut column) = (None::<usize>, None::<usize>);
    let (mut end_line, mut end_column) = (None::<usize>, None::<usize>);
    let mut message = first;
    for (i, _) in first.match_indices(':') {
        let mut parts = first[i + 1..].splitn(3, ':');
        let (Some(l), Some(c), Some(text)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let (c, end, text) = if let Some((start, last_line)) = c.split_once('-') {
            let Some((last_col, message)) = text.split_once(':') else {
                continue;
            };
            let (Ok(last_line), Ok(last_col)) =
                (last_line.parse::<usize>(), last_col.parse::<usize>())
            else {
                continue;
            };
            (start, Some((last_line, last_col)), message)
        } else {
            (c, None, text)
        };
        if let (Ok(l), Ok(c)) = (l.parse::<usize>(), c.parse::<usize>()) {
            if l > 0 && c > 0 {
                if let Some((last_line, last_col)) = end {
                    if last_col == 0 || (last_line, last_col) <= (l, c) {
                        continue;
                    }
                    end_line = Some(last_line);
                    end_column = Some(last_col);
                }
                path = Some(first[..i].to_owned());
                line = Some(l);
                column = Some(c);
                message = text.trim_start();
                break;
            }
        }
    }
    if line.is_none() {
        if let Some((file, reason)) = first.split_once(": ") {
            if file.ends_with(".ink") || file.starts_with("std:") || file.ends_with("ink.json") {
                path = Some(file.into());
                message = reason;
            }
        }
    }
    json!({"severity":"error","code":"ink.check","path":path,"line":line,"column":column,
        "end_line":end_line,"end_column":end_column,
        "message":message,"details":error})
}
pub fn check(path: &Path) -> LangResult<Value> {
    let loaded = modules::load(path)?;
    let module = crate::core::CheckedModule::from_source(loaded.program)?;
    Ok(
        json!({"format":1,"ok":true,"diagnostics":[],"identity":module.identity()?,
        "sources":loaded.files.iter().map(|f|json!({"module":f.module,"path":f.path,"sha256":f.sha256})).collect::<Vec<_>>()}),
    )
}
pub fn command(args: &[String]) -> LangResult<()> {
    let tail = &args[1..];
    let value = match args[0].as_str() {
        "new" => starter::create(tail)?,
        "guide" if tail.len() <= 1 => {
            let guide = index::guide(tail.first().map(String::as_str).unwrap_or(""))?;
            use std::io::Write;
            return std::io::stdout()
                .lock()
                .write_all(guide.as_bytes())
                .map_err(|e| e.to_string());
        }
        "lsp" if tail.is_empty() || tail == ["--stdio"] => {
            return lsp::serve(std::io::stdin().lock(), std::io::stdout().lock())
        }
        "dev" => return live::command(tail),
        "debug" => live::debug_command(tail)?,
        "test" => tests::run(tail)?,
        "targets" if tail.len() == 1 => targets::report(Path::new(&tail[0]))?,
        "examples" if tail.len() <= 1 => {
            index::examples(tail.first().map(String::as_str).unwrap_or(""))
        }
        "reference" => match tail {
            [] => index::reference(""),
            [search] if search != "--package" => index::reference(search),
            [flag, path] if flag == "--package" => index::package(Path::new(path), "")?,
            [search, flag, path] if flag == "--package" => index::package(Path::new(path), search)?,
            [flag, path, search] if flag == "--package" => index::package(Path::new(path), search)?,
            _ => return Err(HELP.into()),
        },
        _ => return Err(HELP.into()),
    };
    println!("{value}");
    if value["ok"] == false {
        return Err("one or more Ink tests failed".into());
    }
    Ok(())
}
