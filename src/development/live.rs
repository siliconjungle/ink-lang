//! Trusted local editing only. Untrusted published source belongs in sandbox.
use super::*;
use crate::modules::{FileSources, Incremental, ModuleLimits, Reuse, Sources};
use crate::{core::CheckedModule, eval, stateful::Runtime};
use std::collections::BTreeMap;
use std::sync::Arc;
#[path = "debug.rs"]
mod debug;
pub(super) use debug::command as debug_command;

#[derive(Default)]
pub struct Overlays {
    pub documents: BTreeMap<PathBuf, String>,
    /// If supplied, imports are confined to these canonical workspace roots.
    pub roots: Vec<PathBuf>,
}
impl Sources for Overlays {
    fn resolve(&self, from: Option<&Path>, import: &Path) -> LangResult<PathBuf> {
        let path = from
            .and_then(Path::parent)
            .unwrap_or(Path::new(""))
            .join(import);
        let resolved = if self.documents.contains_key(&path) {
            path
        } else {
            FileSources.resolve(from, import)?
        };
        if !self.roots.is_empty()
            && (resolved.extension().is_none_or(|e| e != "ink")
                || !self.roots.iter().any(|root| resolved.starts_with(root)))
        {
            return Err(format!(
                "{}: import outside workspace roots",
                resolved.display()
            ));
        }
        Ok(resolved)
    }
    fn read(&self, path: &Path, limit: usize) -> LangResult<String> {
        if let Some(text) = self.documents.get(path) {
            if text.len() > limit {
                return Err(format!("{}: editor document exceeds limit", path.display()));
            }
            return Ok(text.clone());
        }
        if !self.roots.is_empty() {
            let canonical = path.canonicalize().map_err(|e| e.to_string())?;
            if canonical.extension().is_none_or(|e| e != "ink")
                || !self.roots.iter().any(|root| canonical.starts_with(root))
            {
                return Err("refusing to read outside the editor workspace".into());
            }
        }
        FileSources.read(path, limit)
    }
}
pub(super) fn canonical(path: &Path) -> LangResult<PathBuf> {
    if let Ok(file) = path.canonicalize() {
        return Ok(file);
    }
    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
    Ok(path
        .parent()
        .ok_or("expected document parent")?
        .canonicalize()
        .map_err(|e| e.to_string())?
        .join(path.file_name().ok_or("expected document name")?))
}
struct Revision {
    loaded: modules::Loaded,
    module: Arc<CheckedModule>,
    runtime: Option<Runtime>,
    origins: Option<crate::origins::SourceMap>,
}
impl Revision {
    fn new(loaded: modules::Loaded, module: Arc<CheckedModule>) -> LangResult<Self> {
        // A pure preview has no state to initialize, record, or rewind.
        let runtime = if module.pure_program().is_ok() {
            None
        } else {
            Some(Runtime::from_checked(&module)?)
        };
        Ok(Self {
            loaded,
            module,
            runtime,
            origins: None,
        })
    }
    fn prepare(&self, entry: &str, arguments: &Value) -> LangResult<Option<Vec<eval::Value>>> {
        if self
            .loaded
            .package_exports
            .as_ref()
            .is_some_and(|names| !names.contains(entry))
        {
            return Err("private package entry".into());
        }
        let p = self.module.program();
        if let Some(f) = p.functions.iter().find(|f| f.name == entry) {
            let args = arguments.as_array().ok_or("expected argument array")?;
            if args.len() != f.params.len() {
                return Err(format!("{entry} expects {} arguments", f.params.len()));
            }
            let args = args
                .iter()
                .zip(&f.params)
                .map(|(v, (_, t))| eval::Value::from_program_json(v, t, p))
                .collect::<LangResult<_>>()?;
            Ok(Some(args))
        } else if p.actions.iter().any(|a| a.name == entry) {
            Ok(None)
        } else {
            Err(format!("unknown action {entry}"))
        }
    }
    fn invoke(&mut self, entry: &str, arguments: &Value) -> LangResult<Value> {
        if let Some(args) = self.prepare(entry, arguments)? {
            Ok(json!({"value":eval::call_checked(&self.module,entry,args,&mut 10_000_000)?.json()}))
        } else {
            let runtime = self
                .runtime
                .as_mut()
                .ok_or_else(|| format!("unknown action {entry}"))?;
            Ok(runtime.invoke_json(entry, arguments)?.json())
        }
    }
}
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Step {
    entry: String,
    arguments: Value,
    reply: Value,
}

/// A checked development runtime with an atomic, replay-based reload boundary.
/// Replay runs against a fresh runtime. It never sends past events to a host.
#[derive(Default)]
pub struct Live {
    cache: Incremental,
    revision: Option<Revision>,
    tape: Vec<Step>,
    preview: Option<debug::Cursor>,
}
impl Live {
    pub fn stats(&self) -> Reuse {
        self.cache.stats()
    }
    pub fn source(&self) -> Option<&modules::Loaded> {
        self.revision.as_ref().map(|r| &r.loaded)
    }
    pub fn history_len(&self) -> usize {
        self.tape.len()
    }
    pub fn reload(&mut self, path: &Path, sources: &dyn Sources, reset: bool) -> LangResult<Value> {
        let is_package = path.file_name().is_some_and(|n| n == "ink.json")
            || path.extension().is_some_and(|e| e == "inkpkg");
        let (loaded, module) = if is_package {
            let loaded = modules::load(path)?;
            let module = CheckedModule::from_source(loaded.program.clone())?;
            (loaded, Arc::new(module))
        } else {
            self.cache
                .read_checked(path, sources, ModuleLimits::DEVELOPMENT)?
        };
        let mut candidate = Revision::new(loaded, module)?;
        if !reset {
            Self::replay(&self.tape, &mut candidate)?;
        }
        let identity = candidate.module.identity()?;
        let files = candidate.loaded.files.len();
        if reset {
            self.tape.clear();
        }
        self.revision = Some(candidate);
        self.preview = None;
        Ok(
            json!({"identity":identity,"files":files,"replayed":self.tape.len(),"cache":if is_package{Reuse::default()}else{self.cache.stats()}}),
        )
    }
    fn replay(history: &[Step], candidate: &mut Revision) -> LangResult<()> {
        for (i, step) in history.iter().enumerate() {
            let reply = candidate
                .invoke(&step.entry, &step.arguments)
                .map_err(|e| format!("replay failed at call {i}: {e}"))?;
            if reply != step.reply {
                return Err(format!("replay diverged at call {i} ({})", step.entry));
            }
        }
        Ok(())
    }
    pub fn call(&mut self, entry: &str, arguments: Value) -> LangResult<Value> {
        if self.tape.len() >= 10_000 {
            return Err("development history limit, reset or rewind".into());
        }
        let revision = self
            .revision
            .as_mut()
            .ok_or("no successfully checked revision")?;
        let reply = revision.invoke(entry, &arguments)?;
        self.preview = None;
        // A pure preview is stateless and may freely change on the next edit.
        if reply.get("committed").is_some() {
            self.tape.push(Step {
                entry: entry.into(),
                arguments,
                reply: reply.clone(),
            });
        }
        Ok(reply)
    }
    pub fn rewind(&mut self, keep: usize) -> LangResult<()> {
        let slice = self
            .tape
            .get(..keep)
            .ok_or("history position outside recording")?;
        let r = self
            .revision
            .as_mut()
            .ok_or("no successfully checked revision")?;
        if r.runtime.is_none() {
            debug_assert!(self.tape.is_empty());
            self.preview = None;
            return Ok(());
        }
        let mut candidate = Runtime::from_checked(&r.module)?;
        for (i, step) in slice.iter().enumerate() {
            let reply = candidate.invoke_json(&step.entry, &step.arguments)?.json();
            if reply != step.reply {
                return Err(format!("replay diverged at call {i}"));
            }
        }
        r.runtime = Some(candidate);
        self.preview = None;
        self.tape.truncate(keep);
        Ok(())
    }
    pub fn history(&self) -> Value {
        json!(self.tape)
    }
}

#[derive(serde::Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Edit {
        path: PathBuf,
        source: String,
    },
    Close {
        path: PathBuf,
    },
    Reload,
    Reset,
    Call {
        entry: String,
        arguments: Value,
    },
    Rewind {
        keep: usize,
    },
    History,
    Debug {
        entry: String,
        arguments: Value,
        limit: Option<usize>,
    },
    Trace,
    Step {
        mode: debug::Mode,
        index: Option<usize>,
        file: Option<usize>,
        line: Option<usize>,
        column: Option<usize>,
    },
}
fn request(live: &mut Live, editor: &mut Overlays, root: &Path, line: &str) -> LangResult<Value> {
    let op: Request = serde_json::from_str(line).map_err(|e| e.to_string())?;
    let parent = root.parent().unwrap_or(Path::new(""));
    let mut reset = false;
    match op {
        Request::Edit { path, source } => {
            editor
                .documents
                .insert(canonical(&parent.join(path))?, source);
        }
        Request::Close { path } => {
            editor.documents.remove(&canonical(&parent.join(path))?);
        }
        Request::Reload => {}
        Request::Reset => {
            reset = true;
        }
        Request::Call { entry, arguments } => return live.call(&entry, arguments),
        Request::History => return Ok(live.history()),
        Request::Debug {
            entry,
            arguments,
            limit,
        } => return live.debug(&entry, &arguments, limit),
        Request::Trace => return live.trace(),
        Request::Step {
            mode,
            index,
            file,
            line,
            column,
        } => return live.cursor()?.step(mode, index, file, line, column),
        Request::Rewind { keep } => {
            live.rewind(keep)?;
            return Ok(json!({"history":keep}));
        }
    }
    live.reload(root, editor, reset)
}

pub(super) fn command(args: &[String]) -> LangResult<()> {
    use std::io::{BufRead, Write};
    let path = args.first().ok_or("dev requires SOURCE [--stdio]")?;
    let root = canonical(Path::new(path))?;
    let mut live = Live::default();
    let mut editor = Overlays::default();
    if args.len() == 1 {
        println!("{}", live.reload(&root, &editor, true)?);
        return Ok(());
    }
    if args.len() != 2 || args[1] != "--stdio" {
        return Err("expected dev SOURCE [--stdio]".into());
    }
    if root.extension().is_none_or(|e| e != "ink") {
        return Err("editable overlays require a local .ink root".into());
    }
    let write = |result: LangResult<Value>| -> LangResult<()> {
        let value = match result {
            Ok(v) => json!({"ok":true,"result":v}),
            Err(e) => json!({"ok":false,"diagnostic":diagnostic(&e,Some(&root))}),
        };
        let mut output = std::io::stdout().lock();
        writeln!(output, "{value}")
            .and_then(|_| output.flush())
            .map_err(|e| e.to_string())
    };
    write(live.reload(&root, &editor, true))?;
    for line in std::io::stdin().lock().lines() {
        write(request(
            &mut live,
            &mut editor,
            &root,
            &line.map_err(|e| e.to_string())?,
        ))?;
    }
    Ok(())
}
