//! Cache only program outputs. Each graph is identified by all its imports,
//! with the current working directory removed for temporary build roots.
//! Asset reads, shader validation, frame checks and Cargo run on every build.
use super::*;
use crate::build_cache;
use serde::de::DeserializeOwned;

#[derive(Serialize, Deserialize)]
pub(super) struct Source {
    pub path: PathBuf,
    pub module: String,
    pub sha256: String,
}

pub(super) struct Debug {
    pub files: Vec<modules::SourceFile>,
    pub module: CheckedModule,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Output<T> {
    pub sources: Vec<Source>,
    pub code: T,
    pub graphics: Option<(String, Vec<Value>)>,
    // Source maps always use this build's actual declarations and locations.
    #[serde(skip)]
    pub debug: Option<Debug>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Cpu {
    pub config: Configuration,
    pub timed: bool,
    pub core: String,
    pub frame: Value,
    pub borrows: Option<Value>,
    pub javascript: Option<String>,
    pub rust: Option<state_native::ProjectSource>,
    pub exports: String,
    pub typed: Option<ink_lowering_rust::native_app::Project>,
}

fn compile<T: Serialize + DeserializeOwned>(
    path: &Path,
    kind: &str,
    options: impl Serialize,
    maps: bool,
    graphics: bool,
    emit: impl FnOnce(&modules::Loaded, &CheckedModule) -> LangResult<T>,
) -> LangResult<Output<T>> {
    let cwd = std::env::current_dir().ok();
    let location = |p: &Path| {
        cwd.as_deref()
            .and_then(|dir| p.strip_prefix(dir).ok())
            .map(|p| Path::new(".").join(p))
            .unwrap_or_else(|| p.to_owned())
    };
    let inputs = if !maps
        && path.extension().is_some_and(|ext| ext == "ink")
        && std::env::var_os(build_cache::DIRECTORY).is_some_and(|v| !v.is_empty())
    {
        modules::source_inputs(path).ok().map(|files| {
            files
                .into_iter()
                .map(|file| (location(&file.path), file.sha256))
                .collect::<Vec<_>>()
        })
    } else {
        None
    };
    build_cache::stage(
        kind,
        || Some((inputs.as_ref()?, options, graphics)),
        || {
            let (loaded, module) = modules::load_checked(path)?;
            let code = emit(&loaded, &module)?;
            let sources = loaded
                .files
                .iter()
                .map(|file| Source {
                    path: location(&file.path),
                    module: file.module.clone(),
                    sha256: file.sha256.clone(),
                })
                .collect();
            let graphics = if graphics {
                loaded.graphics.map(|g| (g.wgsl, g.origins))
            } else {
                None
            };
            Ok(Output {
                sources,
                code,
                graphics,
                debug: maps.then_some(Debug {
                    files: loaded.files,
                    module,
                }),
            })
        },
        |out| {
            inputs.as_ref().is_some_and(|files| {
                files
                    .iter()
                    .map(|(p, h)| (p, h))
                    .eq(out.sources.iter().map(|file| (&file.path, &file.sha256)))
            })
        },
    )
}

pub(super) fn graphics(path: &Path, maps: bool) -> LangResult<Output<()>> {
    compile(path, "app-graphics", (), maps, true, |_, _| Ok(()))
}

pub(super) fn cpu(req: &Request) -> LangResult<Output<Cpu>> {
    let kind = if req.typed {
        "app-typed-rust"
    } else if req.native || req.cpu == "wasm32" {
        "app-rust"
    } else {
        "app-javascript"
    };
    let options = (
        req.config,
        req.step,
        req.frame,
        req.web,
        req.native,
        req.typed,
        req.cpu,
        &req.shared_records,
        &req.rust_borrows,
        &req.borrow_types,
    );
    compile(
        req.source,
        kind,
        options,
        req.source_map,
        req.shader.is_none() && req.graphics.is_none(),
        |loaded, module| {
            ink_core::declarations::indexed(module.program(), || emit_cpu(loaded, module, req))
        },
    )
}

fn emit_cpu(loaded: &modules::Loaded, module: &CheckedModule, req: &Request) -> LangResult<Cpu> {
    let timed = verify_entries(module, &loaded.files, req)?;
    let parameters = borrow_parameters(
        module,
        &loaded.type_names,
        &req.rust_borrows,
        &req.borrow_types,
    )?;
    let plan = requested_borrows(module, &parameters)?;
    let mut shared = BTreeSet::new();
    for name in &req.shared_records {
        let linked = loaded
            .type_names
            .resolve(name)
            .ok_or_else(|| format!("unknown --native-share-records type {name}"))?;
        if name.starts_with("Ink.Application.") || !module.program().records.contains_key(linked) {
            return Err(format!("expected a private native record {name}"));
        }
        shared.insert(linked.to_owned());
    }
    let config: Configuration = serde_json::from_value(
        eval::call_checked(module, req.config, vec![], &mut 2_000_000)?.json(),
    )
    .map_err(|e| format!("application configuration: {e}"))?;
    let frame = eval::call_checked(module, req.frame, vec![], &mut 200_000)?.json();
    let borrows = if let Some(plan) = &plan {
        let physical = plan.physical().ok_or("missing physical borrow plan")?;
        Some(json!({"parameters":parameters,"plan":physical.plan()}))
    } else {
        None
    };
    let javascript = (req.web && req.cpu == "javascript")
        .then(|| crate::javascript::lower_application(module))
        .transpose()?;
    let rust = ((req.web && req.cpu == "wasm32") || (req.native && !req.typed))
        .then(|| match &plan {
            Some(plan) => state_native::project_planned(plan),
            None => state_native::project_checked(module, state_native::TableStorage::Ordered),
        })
        .transpose()?;
    let typed = req
        .typed
        .then(|| ink_lowering_rust::native_app::project(module, plan.as_ref(), &shared))
        .transpose()?;
    let exports = if req.native {
        loaded.type_names.rust_exports(module.program())
    } else {
        String::new()
    };
    Ok(Cpu {
        config,
        timed,
        core: module.identity()?,
        frame,
        borrows,
        javascript,
        rust,
        exports,
        typed,
    })
}
