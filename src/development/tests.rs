//! Explicit test-file convention. Every executed case is a pure Bool function
//! run against a fully checked source closure: either `fn test_name()` or a
//! seeded `fn test_name(seed: u64)`, which runs once per requested seed.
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
/// Seeds a seeded test runs with when none are requested.
const DEFAULT_SEEDS: std::ops::Range<u64> = 0..8;
const MAX_SEEDS: u64 = 65_536;
const USAGE: &str =
    "test [FILE_OR_DIRECTORY] [--list] [--deep-tests] [--seed N | --seeds FIRST:END | --replay TOKEN]";

/// Names one failing run: `it1-SEED-NAME`. The source is not part of it, so a
/// token replays the same seed against whatever the test now says.
fn replay_token(name: &str, seed: u64) -> String {
    format!("it1-{seed}-{name}")
}
fn parse_replay(token: &str) -> Option<(u64, &str)> {
    let (seed, name) = token.strip_prefix("it1-")?.split_once('-')?;
    (name.starts_with("test_")).then_some((seed.parse().ok()?, name))
}

struct Options<'a> {
    list: bool,
    deep: bool,
    path: Option<&'a str>,
    seeds: std::ops::Range<u64>,
    only: Option<&'a str>,
}
fn options(args: &[String]) -> LangResult<Options<'_>> {
    let mut parsed = Options {
        list: false,
        deep: false,
        path: None,
        seeds: DEFAULT_SEEDS,
        only: None,
    };
    let mut selected = false;
    let mut words = args.iter();
    while let Some(word) = words.next() {
        let mut select = |range| {
            if std::mem::replace(&mut selected, true) {
                return Err(USAGE.to_string());
            }
            parsed.seeds = range;
            Ok(())
        };
        match word.as_str() {
            "--list" => parsed.list = true,
            "--deep-tests" if !parsed.deep => parsed.deep = true,
            "--seed" => {
                let seed: u64 = words.next().and_then(|n| n.parse().ok()).ok_or(USAGE)?;
                select(seed..seed.checked_add(1).ok_or(USAGE)?)?;
            }
            "--seeds" => {
                let (first, end) = words.next().and_then(|r| r.split_once(':')).ok_or(USAGE)?;
                let (first, end): (u64, u64) = (
                    first.parse().map_err(|_| USAGE)?,
                    end.parse().map_err(|_| USAGE)?,
                );
                if first >= end || end - first > MAX_SEEDS {
                    return Err(format!("--seeds needs 1 to {MAX_SEEDS} seeds as FIRST:END"));
                }
                select(first..end)?;
            }
            "--replay" => {
                let (seed, name) = words.next().and_then(|t| parse_replay(t)).ok_or(USAGE)?;
                select(seed..seed.checked_add(1).ok_or(USAGE)?)?;
                parsed.only = Some(name);
            }
            flag if flag.starts_with("--") => return Err(USAGE.into()),
            path if parsed.path.is_none() => parsed.path = Some(path),
            _ => return Err(USAGE.into()),
        }
    }
    Ok(parsed)
}

pub(super) fn run(args: &[String]) -> LangResult<Value> {
    let options = options(args)?;
    if options.deep && !options.list {
        return eval::with_deep_test_stack(|call| run_cases(options, call));
    }
    run_cases(options, &eval::call_checked)
}

fn run_cases(
    options: Options<'_>,
    call: &dyn Fn(&CheckedModule, &str, Vec<eval::Value>, &mut u64) -> LangResult<eval::Value>,
) -> LangResult<Value> {
    let Options {
        list,
        path,
        seeds,
        only,
        ..
    } = options;
    let mut cases = vec![];
    let mut failures = 0;
    let paths = discover(path.map(Path::new).unwrap_or(Path::new(".")))?;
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
                    || only.is_some_and(|name| name != f.name)
                    || loaded
                        .package_exports
                        .as_ref()
                        .is_some_and(|e| !e.contains(&f.name))
                {
                    continue;
                }
                count += 1;
                let seeded = matches!(f.params.as_slice(), [(_, Type::U64)]);
                // A test that advances a whole game frame needs far more than
                // a rule test. Passing tests report the fuel they used, as before.
                // Each seed of a seeded test has the whole allowance.
                let mut used = 0;
                let mut ran = 0;
                let mut failed_seed = None;
                let verdict = if !(f.params.is_empty() || seeded) || f.result != Type::Bool {
                    Err("expected fn test_name()->Bool or fn test_name(seed:u64)->Bool".to_string())
                } else if only.is_some() && !seeded {
                    Err("a replay token names a seeded test".to_string())
                } else if list {
                    Ok("listed")
                } else {
                    let runs = if seeded { seeds.clone() } else { 0..1 };
                    let mut verdict = Ok("passed");
                    for seed in runs {
                        let mut fuel = TEST_FUEL;
                        let arguments = if seeded {
                            vec![eval::Value::U64(seed)]
                        } else {
                            vec![]
                        };
                        let result = call(&module, &f.name, arguments, &mut fuel);
                        used += TEST_FUEL - fuel;
                        ran += 1;
                        let error = match result {
                            Ok(eval::Value::Bool(true)) => continue,
                            Ok(_) => "test returned false".to_string(),
                            Err(error) => error,
                        };
                        if seeded {
                            failed_seed = Some(seed);
                        }
                        verdict = Err(error);
                        break;
                    }
                    verdict
                };
                if verdict.is_err() {
                    failures += 1;
                }
                let mut case = json!({"path":file,"name":f.name,"status":verdict.as_ref().copied().unwrap_or("failed"),
                    "fuel":used,"error":verdict.err()});
                if seeded {
                    case["seeds"] = json!(ran);
                }
                if let Some(seed) = failed_seed {
                    case["seed"] = json!(seed);
                    case["replay"] = json!(replay_token(&f.name, seed));
                }
                cases.push(case);
            }
            if count == 0 && only.is_none() {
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
    if only.is_some() && cases.is_empty() {
        return Err("the replay token names no test in these files".into());
    }
    Ok(json!({"format":1,"ok":failures==0,"files":paths.len(),"failures":failures,"tests":cases}))
}
