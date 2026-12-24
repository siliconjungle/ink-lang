//! Explicit test-file convention. All executed cases must be pure zero-argument
//! Bool functions and run against a fully checked source closure.
use super::*;
use crate::{
    core::{CheckedModule, Type},
    eval,
};
const TEST_FUEL: u64 = 400_000_000;

fn discover(path: &Path) -> LangResult<Vec<PathBuf>> {
    if path.is_file() {
        return Ok(vec![path.to_owned()]);
    }
    let mut pending = vec![path.to_owned()];
    let mut files = vec![];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))? {
            let e = entry.map_err(|e| e.to_string())?;
            let kind = e.file_type().map_err(|e| e.to_string())?;
            let name = e.file_name();
            let name = name.to_string_lossy();
            if kind.is_dir()
                && !name.starts_with('.')
                && !matches!(
                    name.as_ref(),
                    "target" | "build" | "vendor" | "node_modules"
                )
            {
                pending.push(e.path());
            } else if kind.is_file() && (name.ends_with(".test.ink") || name.ends_with("_test.ink"))
            {
                files.push(e.path());
            }
        }
    }
    files.sort();
    Ok(files)
}
pub(super) fn run(args: &[String]) -> LangResult<Value> {
    let list = args.iter().any(|s| s == "--list");
    let paths: Vec<_> = args.iter().filter(|s| *s != "--list").collect();
    if paths.len() > 1 {
        return Err("test [FILE_OR_DIRECTORY] [--list]".into());
    }
    let mut cases = vec![];
    let mut failures = 0;
    let paths = discover(paths.first().map(Path::new).unwrap_or(Path::new(".")))?;
    if paths.is_empty() {
        return Err("no *.test.ink or *_test.ink files found".into());
    }
    for file in &paths {
        let result = (|| {
            let loaded = modules::load(file)?;
            let module = CheckedModule::from_source(loaded.program)?;
            let mut count = 0;
            for f in &module.program().functions {
                if !f.name.starts_with("test_")
                    || loaded
                        .package_exports
                        .as_ref()
                        .is_some_and(|e| !e.contains(&f.name))
                {
                    continue;
                }
                count += 1;
                // A test that advances a whole game frame needs far more than
                // a rule test. Passing tests report the fuel they used, as before.
                let mut fuel = TEST_FUEL;
                let verdict = if !f.params.is_empty() || f.result != Type::Bool {
                    Err("expected fn test_name()->Bool".to_string())
                } else if list {
                    Ok("listed")
                } else {
                    eval::call_checked(&module, &f.name, vec![], &mut fuel).and_then(|value| {
                        match value {
                            eval::Value::Bool(true) => Ok("passed"),
                            _ => Err("test returned false".to_string()),
                        }
                    })
                };
                if verdict.is_err() {
                    failures += 1;
                }
                cases.push(json!({"path":file,"name":f.name,"status":verdict.as_ref().copied().unwrap_or("failed"),
                    "fuel":TEST_FUEL-fuel,"error":verdict.err()}));
            }
            if count == 0 {
                return Err("test file has no test_ functions".to_string());
            }
            Ok::<_, String>(())
        })();
        if let Err(error) = result {
            failures += 1;
            cases.push(
                json!({"path":file,"status":"failed","diagnostic":diagnostic(&error,Some(file))}),
            );
        }
    }
    Ok(json!({"format":1,"ok":failures==0,"files":paths.len(),"failures":failures,"tests":cases}))
}
