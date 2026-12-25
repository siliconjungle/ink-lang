//! Assemble named, trusted application entries and immutable assets. User packages
//! execute through the separate metered host, never through a native build.
use crate::{
    core::{ActionKind, CheckedModule, Type},
    development::maps::{Maps, ShaderMaps},
    eval, graphics, modules, render, runtime, state_native, LangResult,
};
use render::schema::{Frame, Resource};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
pub const HELP:&str="ink build-app SOURCE CONFIGURATION STEP --frame FUNCTION [--graphics SOURCE | --shader FILE] [--target web|native|all] [--web-cpu javascript|wasm32] [--web-transfer json|words] [--native-typed] [--native-share-records MODULE.TYPE,...] [--rust-borrow FUNCTION.PARAMETER,...] [--rust-borrow-type MODULE.TYPE,...] [--web-graphics both|webgpu|webgl2] [--source-map] [--cargo PATH] -o FRESH_DIRECTORY";
struct Request<'a> {
    source: &'a Path,
    config: &'a str,
    step: &'a str,
    frame: &'a str,
    graphics: Option<&'a Path>,
    shader: Option<&'a Path>,
    web: bool,
    native: bool,
    typed: bool,
    shared_records: BTreeSet<&'a str>,
    source_map: bool,
    rust_borrows: BTreeSet<&'a str>,
    borrow_types: BTreeSet<&'a str>,
    cpu: &'a str,
    transfer: &'a str,
    graphics_api: &'a str,
    output: &'a Path,
    cargo: String,
}
impl<'a> Request<'a> {
    fn parse(args: &'a [String]) -> LangResult<Self> {
        let [source, config, step, rest @ ..] = args else {
            return Err(HELP.into());
        };
        let mut options = BTreeMap::new();
        let mut source_map = false;
        let mut typed = false;
        let mut rest = rest.iter();
        while let Some(key) = rest.next() {
            if key == "--native-typed" {
                if typed {
                    return Err("repeated --native-typed".into());
                }
                typed = true;
                continue;
            }
            if key == "--source-map" && !source_map {
                source_map = true;
                continue;
            }
            let value = rest.next().ok_or(HELP)?;
            if !matches!(
                key.as_str(),
                "--frame"
                    | "--graphics"
                    | "--shader"
                    | "--target"
                    | "--web-cpu"
                    | "--web-transfer"
                    | "--rust-borrow"
                    | "--rust-borrow-type"
                    | "--native-share-records"
                    | "--web-graphics"
                    | "--cargo"
                    | "-o"
            ) || options.insert(key.as_str(), value.as_str()).is_some()
            {
                return Err(format!("unknown or repeated argument {key}\n{HELP}"));
            }
        }
        let get = |name: &str| options.get(name).copied();
        let target = get("--target").unwrap_or("all");
        let cpu = get("--web-cpu").unwrap_or("javascript");
        let transfer = get("--web-transfer").unwrap_or("json");
        let graphics_api = get("--web-graphics").unwrap_or("both");
        if !matches!(target, "native" | "web" | "all")
            || !matches!(transfer, "json" | "words")
            || get("--web-transfer").is_some() && (cpu != "wasm32" || target == "native")
            || !matches!(cpu, "javascript" | "wasm32")
            || !matches!(graphics_api, "both" | "webgpu" | "webgl2")
            || get("--shader").is_some() && get("--graphics").is_some()
            || target == "native" && (get("--web-cpu").is_some() || get("--web-graphics").is_some())
        {
            return Err(HELP.into());
        }
        if typed && (target == "web" || source_map) {
            return Err("--native-typed requires a native output without --source-map".into());
        }
        let mut shared_records = BTreeSet::new();
        if let Some(list) = get("--native-share-records") {
            if !typed {
                return Err("--native-share-records requires --native-typed".into());
            }
            for name in list.split(',') {
                if name.is_empty() || !shared_records.insert(name) {
                    return Err("empty or duplicate --native-share-records".into());
                }
            }
        }
        let mut rust_borrows = BTreeSet::new();
        if let Some(list) = get("--rust-borrow") {
            if target == "web" && cpu != "wasm32" {
                return Err("--rust-borrow needs a Rust or Rust-Wasm target".into());
            }
            for name in list.split(',') {
                if name.is_empty() || !rust_borrows.insert(name) {
                    return Err("empty or duplicate --rust-borrow parameter".into());
                }
            }
        }
        let mut borrow_types = BTreeSet::new();
        if let Some(list) = get("--rust-borrow-type") {
            if target == "web" && cpu != "wasm32" {
                return Err("--rust-borrow-type needs a Rust or Rust-Wasm target".into());
            }
            for name in list.split(',') {
                if name.is_empty() || !borrow_types.insert(name) {
                    return Err("empty or duplicate --rust-borrow-type".into());
                }
            }
        }
        Ok(Self {
            typed,
            shared_records,
            rust_borrows,
            borrow_types,
            source: Path::new(source),
            config,
            step,
            frame: get("--frame").ok_or(HELP)?,
            graphics: get("--graphics").map(Path::new),
            shader: get("--shader").map(Path::new),
            web: target != "native",
            native: target != "web",
            source_map,
            cpu,
            transfer,
            graphics_api,
            output: Path::new(get("-o").ok_or(HELP)?),
            cargo: get("--cargo")
                .map(String::from)
                .or_else(|| std::env::var("INK_CARGO").ok())
                .unwrap_or("cargo".into()),
        })
    }
}
struct Staging(Option<PathBuf>);
impl Staging {
    fn start(output: &Path) -> LangResult<Self> {
        if output.file_name().is_none() || fs::symlink_metadata(output).is_ok() {
            return Err("build-app requires a fresh output directory".into());
        }
        let parent = output.parent().unwrap_or(Path::new("."));
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        for _ in 0..64 {
            let path = parent.join(format!(
                ".ink-build-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(Some(path))),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("cannot reserve staging directory".into())
    }
    fn finish(mut self, output: &Path) -> LangResult<()> {
        if fs::symlink_metadata(output).is_ok() {
            return Err("application output appeared during build".into());
        }
        fs::rename(self.0.as_ref().unwrap(), output).map_err(|e| e.to_string())?;
        self.0 = None;
        Ok(())
    }
}
impl Drop for Staging {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            let _ = fs::remove_dir_all(path);
        }
    }
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Size {
    width: u32,
    height: u32,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Asset {
    name: String,
    path: PathBuf,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Configuration {
    id: String,
    title: String,
    size: Size,
    render_size: Size,
    buffers: Vec<Asset>,
    audio: Vec<Asset>,
}
// Resource limits for trusted application bundles. Individual buffers must
// still fit the portable WebGPU storage binding limit. Audio validation
// examines a whole file, so its working set is bounded by the same limit.
const ASSET_BYTES: usize = 128 * 1024 * 1024;
const BUNDLE_BYTES: usize = 2 * 1024 * 1024 * 1024;
const CHUNK_BYTES: usize = 65_536;

struct Files {
    manifest: Vec<Value>,
    hashes: BTreeSet<String>,
}

// On APFS the staging directory can own an independent copy without writing
// hundreds of MiB of identical data per build. Clone the open file descriptor
// and hash the staged image. Unsupported volumes use the streaming path.
#[cfg(target_os = "macos")]
fn clone_buffer(input: &fs::File, destination: &Path) -> bool {
    use std::os::{fd::AsRawFd, unix::ffi::OsStrExt};
    let Ok(path) = std::ffi::CString::new(destination.as_os_str().as_bytes()) else {
        return false;
    };
    const CLONE_NOOWNERCOPY: u32 = 0x0002;
    // SAFETY: both the borrowed file and the NUL terminated path live across
    // the call. fclonefileat requires a fresh destination and retains neither.
    unsafe {
        libc::fclonefileat(
            input.as_raw_fd(),
            libc::AT_FDCWD,
            path.as_ptr(),
            CLONE_NOOWNERCOPY,
        ) == 0
    }
}
#[cfg(not(target_os = "macos"))]
fn clone_buffer(_: &fs::File, _: &Path) -> bool {
    false
}

impl Files {
    /// Hash precisely the bytes sent to staging, even when the asset changes
    /// during a build. Files enter the published bundle only on stage.finish.
    fn stage_asset(
        &mut self,
        asset: &Asset,
        kind: &str,
        path: &Path,
        directory: &Path,
        remaining: usize,
    ) -> LangResult<usize> {
        if !path.is_file() {
            return Err(format!("expected asset file {}", path.display()));
        }
        let io = |e: std::io::Error| format!("asset {}: {e}", asset.name);
        let mut input = fs::File::open(path).map_err(io)?;
        let length = input.metadata().map_err(io)?.len();
        if length == 0 || length > ASSET_BYTES as u64 {
            return Err(format!(
                "empty or oversized asset {} ({length} bytes, limit {ASSET_BYTES})",
                path.display()
            ));
        }
        let size = length as usize;
        if size > remaining {
            return Err(format!(
                "application asset budget exceeded at {} ({size} bytes, {remaining} remaining of {BUNDLE_BYTES})",
                asset.name
            ));
        }
        if kind == "buffer" && size % 4 != 0 {
            return Err(format!(
                "{} must be a whole number of little-endian words",
                asset.name
            ));
        }

        let pending = directory.join(".pending");
        let mut output =
            if kind == "buffer" && size >= CHUNK_BYTES && clone_buffer(&input, &pending) {
                input = fs::File::open(&pending).map_err(io)?;
                None
            } else {
                Some(fs::File::create_new(&pending).map_err(io)?)
            };
        let audio = kind == "audio";
        let mut scratch = vec![0; if audio { size } else { size.min(CHUNK_BYTES) }];
        let mut full = Sha256::new();
        let mut chunks = Vec::with_capacity(size.div_ceil(CHUNK_BYTES));
        for offset in (0..size).step_by(CHUNK_BYTES) {
            let start = if audio { offset } else { 0 };
            let bytes = &mut scratch[start..start + (size - offset).min(CHUNK_BYTES)];
            input.read_exact(bytes).map_err(io)?;
            if let Some(output) = &mut output {
                output.write_all(bytes).map_err(io)?;
            }
            full.update(&*bytes);
            chunks.push(format!("{:x}", Sha256::digest(&*bytes)));
        }
        if input.read(&mut [0]).map_err(io)? != 0 {
            return Err(format!("asset {} grew while being copied", asset.name));
        }
        if audio {
            runtime::application::validate_audio(&scratch)
                .map_err(|e| format!("audio {}: {e}", asset.name))?;
        }
        drop(output);
        let hash = format!("{:x}", full.finalize());
        if self.hashes.insert(hash.clone()) {
            fs::rename(pending, directory.join(&hash)).map_err(io)?;
        } else {
            fs::remove_file(pending).map_err(io)?;
        }
        self.manifest.push(json!({
            "name":asset.name, "kind":kind, "size":size, "sha256":hash, "chunks":chunks
        }));
        Ok(size)
    }
}
fn read_asset(path: &Path, limit: usize) -> LangResult<Vec<u8>> {
    if !path.is_file() {
        return Err(format!("expected asset file {}", path.display()));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|f| f.take(1 + limit as u64).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.is_empty() || bytes.len() > limit {
        return Err(format!("empty or oversized asset {}", path.display()));
    }
    Ok(bytes)
}
fn identifier(s: &str) -> bool {
    (1..=96).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        && !s.contains("..")
}
fn assets(root: &Path, c: &Configuration, directory: &Path) -> LangResult<Files> {
    if !identifier(&c.id)
        || c.title.len() > 1024
        || c.title.chars().any(char::is_control)
        || [&c.size, &c.render_size].iter().any(|s| {
            s.width == 0
                || s.height == 0
                || s.width > 16384
                || s.height > 16384
                || s.width * s.height > 33_554_432
        })
        || c.buffers.len() + c.audio.len() > 1024
    {
        return Err("invalid application id, title, dimensions or asset count".into());
    }
    let mut seen = BTreeSet::new();
    let mut files = Files {
        manifest: vec![],
        hashes: BTreeSet::new(),
    };
    let mut remaining = BUNDLE_BYTES;
    for (kind, list) in [("buffer", &c.buffers), ("audio", &c.audio)] {
        for asset in list {
            if !identifier(&asset.name) || !seen.insert(&asset.name) || asset.path.is_absolute() {
                return Err(format!(
                    "invalid or duplicate application asset {}",
                    asset.name
                ));
            }
            let path = fs::canonicalize(root.join(&asset.path))
                .map_err(|e| format!("asset {}: {e}", asset.name))?;
            if !path.starts_with(root) {
                return Err("application asset escapes source directory".into());
            }
            remaining -= files.stage_asset(asset, kind, &path, directory, remaining)?;
        }
    }
    Ok(files)
}
fn validate_buffers(frame: &Frame, graphics: &graphics::Program, files: &Files) -> LangResult<()> {
    let mut layouts = naga::proc::Layouter::default();
    layouts
        .update(graphics.module.to_ctx())
        .map_err(|e| e.to_string())?;
    for frame in std::iter::once(frame).chain(frame.fallback.as_deref()) {
        for pass in &frame.passes {
            if pass.attachments.iter().any(|a| a.clear_parameter.is_some()) {
                return Err("application passes require literal clear values".into());
            }
            for binding in &pass.bindings {
                if binding.resource == Resource::FloatTexture {
                    continue;
                }
                let asset = files
                    .manifest
                    .iter()
                    .find(|a| a["name"] == binding.source && a["kind"] == "buffer")
                    .ok_or_else(|| format!("missing buffer asset {}", binding.source))?;
                let bytes = asset["size"].as_u64().unwrap();
                if binding.resource == Resource::Uniform && bytes > 65_536 {
                    return Err("uniform buffer exceeds portable limit".into());
                }
                for (handle, variable) in graphics.module.global_variables.iter() {
                    if variable
                        .binding
                        .as_ref()
                        .is_none_or(|b| b.group != 0 || b.binding != binding.slot)
                    {
                        continue;
                    }
                    let active = graphics
                        .module
                        .entry_points
                        .iter()
                        .enumerate()
                        .any(|(i, e)| {
                            (e.name == pass.vertex || e.name == pass.fragment)
                                && !graphics.info.get_entry_point(i)[handle].is_empty()
                        });
                    if active && bytes < u64::from(layouts[variable.ty].size) {
                        return Err(format!(
                            "buffer {} is shorter than the shader layout",
                            binding.source
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}
fn write(dir: &Path, name: &str, bytes: impl AsRef<[u8]>) -> LangResult<()> {
    fs::write(dir.join(name), bytes).map_err(|e| format!("{name}: {e}"))
}
fn captures<'a>(files: impl Iterator<Item = &'a modules::SourceFile>) -> LangResult<Vec<Value>> {
    let mut views = BTreeMap::new();
    let mut ids = vec![];
    for file in files {
        if let Some(prior) = views.insert(&file.path, &file.source) {
            if prior != &file.source {
                return Err("CPU and graphics dependencies changed during capture".into());
            }
            continue;
        }
        ids.push(json!({"module":file.module,"sha256":file.sha256}));
    }
    Ok(ids)
}
fn named(files: &[modules::SourceFile], name: &str) -> LangResult<String> {
    files
        .iter()
        .find(|f| f.path == Path::new("std:application"))
        .and_then(|f| f.declarations.iter().find(|d| d.name == name))
        .map(|d| d.linked.clone())
        .ok_or_else(|| format!("missing std:application.{name}"))
}
fn verify_entries(
    module: &CheckedModule,
    files: &[modules::SourceFile],
    req: &Request,
) -> LangResult<bool> {
    let program = module.program();
    let action = program
        .actions
        .iter()
        .find(|a| a.name == req.step)
        .ok_or("missing application step action")?;
    let one = |n| named(files, n).map(Type::Named);
    let timed = action
        .params
        .first()
        .is_some_and(|(_, t)| Some(t) == one("TimedInput").ok().as_ref());
    if action.params.len() != 1
        || action.kind != ActionKind::Change
        || !timed && action.params[0].1 != one("Input")?
        || action.result != one("Output")?
    {
        return Err(
            "application step must be change(app.Input or app.TimedInput) -> app.Output".into(),
        );
    }
    let config = program
        .functions
        .iter()
        .find(|f| f.name == req.config)
        .ok_or("missing application configuration function")?;
    if !config.params.is_empty() || config.result != one("Configuration")? {
        return Err("application configuration must be fn() -> app.Configuration".into());
    }
    Ok(timed)
}
/// A map may contain every private declaration. Move it before the staging
/// directory is published, keeping the served web root free of debug data.
fn debug_map(out: &Path, relative: &str) -> LangResult<()> {
    let path = out.join(format!("{relative}.map"));
    let dest = out.join("debug").join(format!("{relative}.map"));
    fs::create_dir_all(dest.parent().ok_or("missing debug folder")?).map_err(|e| e.to_string())?;
    fs::rename(path, dest).map_err(|e| e.to_string())
}
// Explicit requests only. The core checker binds the loan to this module
// and the named parameter. No changes to the public calling convention are
// allowed, including for dynamic calls or cross-target save bytes.
fn requested_borrows(
    module: &CheckedModule,
    names: &BTreeSet<String>,
) -> LangResult<Option<crate::planning::CheckedPlan>> {
    use crate::{physical, planning};
    if names.is_empty() {
        return Ok(None);
    }
    let carriers = physical::parameter_read_sites(module)?;
    let mut sites = BTreeSet::new();
    for name in names {
        let (function, parameter) = name
            .rsplit_once('.')
            .ok_or("expected --rust-borrow FUNCTION.PARAMETER[,FUNCTION.PARAMETER...]")?;
        let id = physical::parameter_read_site(function, parameter)?;
        if !carriers.contains(&id) || !sites.insert(id) {
            return Err(format!("no eligible immutable parameter {name}"));
        }
    }
    let identity = module.identity()?;
    let step = serde_json::from_value(json!({
        "schema": 1, "semantics": physical::SEMANTICS,
        "input_core_sha256": identity, "borrow_reads": sites
    }))
    .map_err(|e| e.to_string())?;
    let packet = planning::Package {
        schema: 1,
        semantics: planning::SEMANTICS.into(),
        input_core_sha256: identity,
        steps: vec![planning::Step::Physical(step)],
    };
    planning::check(module, &packet).map(Some)
}

/// Expand requested nominal types using the same typed-site allowlist as
/// explicit parameters. No recursion or ownership permission follows from
/// the type name. Persist the actual sites for replay.
fn borrow_parameters(
    module: &CheckedModule,
    types: &modules::SourceTypeNames,
    explicit: &BTreeSet<&str>,
    selectors: &BTreeSet<&str>,
) -> LangResult<BTreeSet<String>> {
    let mut parameters = explicit
        .iter()
        .map(|s| s.to_string())
        .collect::<BTreeSet<_>>();
    if selectors.is_empty() {
        return Ok(parameters);
    }
    let carriers = crate::physical::parameter_read_sites(module)?;
    let mut requested = BTreeMap::new();
    for name in selectors {
        let linked = types
            .resolve(name)
            .ok_or_else(|| format!("unknown --rust-borrow-type {name}, expected MODULE.TYPE"))?;
        requested.insert(linked, (name, false));
    }
    for function in &module.program().functions {
        for (parameter, ty) in &function.params {
            let Type::Named(ty) = ty else { continue };
            let Some((_, used)) = requested.get_mut(ty.as_str()) else {
                continue;
            };
            let id = crate::physical::parameter_read_site(&function.name, parameter)?;
            if carriers.contains(&id) {
                *used = true;
                parameters.insert(format!("{}.{parameter}", function.name));
            }
        }
    }
    for (_, (name, used)) in requested {
        if !used {
            return Err(format!("no eligible immutable parameter of type {name}"));
        }
    }
    Ok(parameters)
}

pub fn command(args: &[String]) -> LangResult<()> {
    let req = Request::parse(args)?;
    let loaded = modules::load(req.source)?;
    let module = CheckedModule::from_source(loaded.program)?;
    let timed = verify_entries(&module, &loaded.files, &req)?;
    let parameters = borrow_parameters(
        &module,
        &loaded.type_names,
        &req.rust_borrows,
        &req.borrow_types,
    )?;
    let plan = requested_borrows(&module, &parameters)?;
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
    let rust_project = || match &plan {
        Some(plan) => state_native::project_planned(plan),
        None => state_native::project_checked(&module, state_native::TableStorage::Ordered),
    };
    let config: Configuration = serde_json::from_value(
        eval::call_checked(&module, req.config, vec![], &mut 2_000_000)?.json(),
    )
    .map_err(|e| format!("application configuration: {e}"))?;
    let canonical = fs::canonicalize(req.source).map_err(|e| e.to_string())?;
    let stage = Staging::start(req.output)?;
    let out = stage.0.as_ref().unwrap();
    let assets_dir = out.join("assets");
    fs::create_dir(&assets_dir).map_err(|e| e.to_string())?;
    let files = assets(
        canonical.parent().ok_or("missing source directory")?,
        &config,
        &assets_dir,
    )?;
    let external = req.graphics.map(modules::load).transpose()?;
    let external_module = external
        .as_ref()
        .map(|ext| CheckedModule::from_source(ext.program.clone()))
        .transpose()?;
    let maps = req
        .source_map
        .then(|| Maps::new(&loaded.files, &module))
        .transpose()?;
    let raw = req
        .shader
        .map(|path| -> LangResult<_> {
            graphics::validate(
                String::from_utf8(read_asset(path, 16_000_000)?).map_err(|e| e.to_string())?,
                vec![],
            )
        })
        .transpose()?;
    let shader = raw
        .as_ref()
        .or_else(|| {
            if let Some(ext) = &external {
                ext.graphics.as_ref()
            } else {
                loaded.graphics.as_ref()
            }
        })
        .ok_or("application needs a graphics block, --graphics SOURCE or --shader FILE")?;
    let sources = captures(
        loaded
            .files
            .iter()
            .chain(external.iter().flat_map(|m| m.files.iter())),
    )?;
    let mut frame = render::checked_frame(&module, req.frame, &shader.wgsl)?;
    validate_buffers(&frame, shader, &files)?;
    if req.typed {
        render::prepare_instances(&mut frame,shader)?;
    }
    let selected: BTreeSet<String> = std::iter::once(&frame)
        .chain(frame.fallback.as_deref())
        .flat_map(|f| f.passes.iter())
        .flat_map(|pass| [pass.vertex.clone(), pass.fragment.clone()])
        .collect();
    let glsl = if req.web && req.graphics_api != "webgpu" {
        Some(shader.glsl(Some(&selected))?)
    } else {
        None
    };
    let mut manifest = json!({"schema":1,"id":config.id,"title":config.title,"size":config.size,"render_size":config.render_size,"assets":files.manifest,
        "step":req.step,"configuration":req.config,"timed":timed,"frame":frame,"frame_entry":req.frame,"native":req.native,
        "web_cpu":req.web.then_some(req.cpu),"web_transfer":req.web.then_some(req.transfer),"web_graphics":req.web.then_some(req.graphics_api),"sources":sources,"core_sha256":module.identity()?,
        "shader_sha256":shader.identity(),"shader_origins":shader.origins});
    if let Some(plan) = &plan {
        let physical = plan.physical().ok_or("missing physical borrow plan")?;
        manifest["rust_borrows"] = json!({"parameters":parameters,"plan":physical.plan()});
    }
    if req.typed {
        manifest["native_typed"] = json!({"shared_records":req.shared_records,"buffers":"assets"});
    }
    let descriptor = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    write(out, "app.json", &descriptor)?;
    let art = out.join("render");
    render::emit(&frame, &shader.wgsl, &art)?;
    if req.source_map && raw.is_none() {
        let graphics = match (&external, &external_module) {
            (Some(ext), Some(checked)) => ShaderMaps::new(&ext.files, checked.identity()?)?,
            _ => ShaderMaps::new(&loaded.files, module.identity()?)?,
        };
        graphics.wgsl(&art.join("shader.wgsl"))?;
        debug_map(out, "render/shader.wgsl")?;
        if let Some(stages) = &glsl {
            graphics.glsl(&out.join("debug/web"), stages)?;
        }
    }
    if req.web {
        let web = out.join("web");
        fs::create_dir(&web).map_err(|e| e.to_string())?;
        runtime::application::emit_web(&web)?;
        write(
            &web,
            "manifest.mjs",
            format!("export default {descriptor};\n"),
        )?;
        write(
            &web,
            "stages.mjs",
            format!("export default {};\n", glsl.unwrap_or(Value::Null)),
        )?;
        fs::copy(art.join("render.mjs"), web.join("render.mjs")).map_err(|e| e.to_string())?;
        fs::create_dir(web.join("assets")).map_err(|e| e.to_string())?;
        for hash in &files.hashes {
            let path = web.join("assets").join(hash);
            fs::hard_link(assets_dir.join(hash), &path)
                .or_else(|_| fs::copy(assets_dir.join(hash), path).map(|_| ()))
                .map_err(|e| e.to_string())?;
        }
        if req.cpu == "javascript" {
            write(
                &web,
                "model.mjs",
                crate::javascript::lower_application(&module)?,
            )?;
            if let Some(maps) = &maps {
                maps.javascript(&web.join("model.mjs"))?;
                debug_map(out, "web/model.mjs")?;
            }
        } else {
            let project = out.join("wasm");
            let mut model = rust_project()?;
            if req.source_map {
                model.source = Maps::keep_symbols(&model.source);
            }
            runtime::emit_rust_project(&model, &project)?;
            if req.transfer == "words" {
                runtime::application::word_uploads(&project, req.step)?;
            }
            runtime::application::emit_wasm(&project, &web, &req.cargo)?;
            if let Some(maps) = &maps {
                maps.rust(&project)?;
                debug_map(out, "wasm/src/lib.rs")?;
                maps.wasm(&web.join("model.wasm"))?;
                debug_map(out, "web/model.wasm")?;
            }
        }
    }
    if req.typed {
        let mut model = ink_lowering_rust::native_app::project(&module, plan.as_ref(), &shared)?;
        model
            .source
            .push_str(&loaded.type_names.rust_exports(module.program()));
        // The generated project owns its inputs. Release the checked trees
        // and linked shader before rustc starts its own memory-intensive work.
        drop((plan, module, external_module, external, raw, loaded.graphics, loaded.files));
        runtime::application::emit_typed_native(out, req.step, timed, &req.cargo, model)?;
    } else if req.native {
        let project = out.join("native");
        let mut model = rust_project()?;
        model
            .source
            .push_str(&loaded.type_names.rust_exports(module.program()));
        if req.source_map {
            model.source = Maps::keep_symbols(&model.source);
        }
        runtime::emit_rust_project(&model, &project)?;
        runtime::application::emit_native(out, req.step, timed, &req.cargo)?;
        if let Some(maps) = &maps {
            maps.rust(&project)?;
            debug_map(out, "native/src/lib.rs")?;
        }
    }
    stage.finish(req.output)?;
    println!(
        "wrote application {} to {}",
        config.id,
        req.output.display()
    );
    Ok(())
}
