use std::{
    env, fs,
    io::Read,
    path::Path,
    process::{Command, ExitCode},
};
use verified_language::{check, core, eval, state_native, stateful, syntax, LangResult};

fn arg_value(args: &[String], flag: &str) -> LangResult<Option<String>> {
    if let Some(i) = args.iter().position(|a| a == flag) {
        Ok(Some(
            args.get(i + 1)
                .ok_or_else(|| format!("missing value for {flag}"))?
                .clone(),
        ))
    } else {
        Ok(None)
    }
}
fn gpu_compile_limits(args: &[String], cmd: &str) -> LangResult<verified_language::runtime::ComputeLimits> {
    const FLAG: &str = "--gpu-max-grouped-scalar-float-ops";
    if args.iter().filter(|arg|arg.as_str()==FLAG).count()>1 { return Err(format!("duplicate {FLAG}")); }
    let mut limits=verified_language::runtime::ComputeLimits::default();
    if let Some(value)=arg_value(args,FLAG)? {
        let target=arg_value(args,"--target")?.unwrap_or_default();
        let supported=matches!(cmd,"build"|"build-model") && matches!(target.as_str(),"gpu"|"webgpu")
            || cmd=="compile" && arg_value(args,"--plan")?.is_some() && matches!(target.as_str(),"wgpu"|"webgpu");
        if !supported {return Err(format!("{FLAG} requires build/build-model --target webgpu/gpu or compile --plan --target webgpu/wgpu"));}
        if value.is_empty() || !value.bytes().all(|b|b.is_ascii_digit()) {return Err(format!("{FLAG} requires a positive integer"));}
        limits.max_grouped_scalar_float_ops=Some(value.parse::<usize>().map_err(|_|format!("{FLAG} is out of range"))?);
        limits.validate()?;
    }
    Ok(limits)
}
fn source(path: &str) -> LangResult<syntax::Program> {
    Ok(verified_language::modules::load(path)?.program)
}
fn source_with_evidence(path:&str,args:&[String])->LangResult<syntax::Program> {
    let termination=arg_value(args,"--termination-proofs")?;
    let mut p=if termination.is_some() {verified_language::modules::load_for_termination(path)?.program} else {source(path)?};
    if let Some(file)=termination {
        p.termination.knowledge=Some(serde_json::from_slice(&read_bounded(&file,verified_language::registry::MAX_VIEW_BYTES)?).map_err(|e|e.to_string())?);
    }
    if let Some(file)=arg_value(args,"--contract-proofs")? {
        verified_language::contracts::attach(&mut p,serde_json::from_slice(&read_bounded(&file,verified_language::registry::MAX_VIEW_BYTES)?).map_err(|e|e.to_string())?)?;
    }
    Ok(p)
}
fn write(path: &str, text: &str) -> LangResult<()> {
    if let Some(p) = Path::new(path).parent() {
        if !p.as_os_str().is_empty() {
            fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
    }
    fs::write(path, text).map_err(|e| e.to_string())
}
fn read_bounded(path: &str, limit: usize) -> LangResult<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|e| e.to_string())?
        .take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > limit {
        return Err("input exceeds size limit".into());
    }
    Ok(bytes)
}
/// For each maintained keep, export the literal pipeline meaning, run the
/// external (untrusted) decomposition producer, and check its proof with the
/// general kernel. Any keep without a checked decomposition is an error, so a
/// build never silently relies on the trusted row-local decomposition.
fn prepare_selection(
    args: &[String],
    p: &syntax::Program,
) -> LangResult<Option<verified_language::optimisation::CheckedSelection>> {
    let selection = arg_value(args, "--selection")?;
    let catalogue = arg_value(args, "--optimise")?.map(|path| {
        let p = Path::new(&path);
        if p.is_dir() {
            p.join("store/snapshot.json").to_string_lossy().into_owned()
        } else {
            path
        }
    });
    if selection.is_some() && catalogue.is_some() {
        return Err("choose --selection or --optimise".into());
    }
    if selection.is_none() && catalogue.is_none() {
        return Ok(None);
    }
    let module = core::CheckedModule::from_source(p.clone())?;
    let package = if let Some(path) = selection {
        verified_language::optimisation::from_bytes(&read_bounded(
            &path, verified_language::registry::MAX_VIEW_BYTES,
        )?)?
    } else {
        // The producer is external and untrusted. Only its bounded data output
        // enters the checker; a catalogue cannot nominate executable scripts.
        let temp = env::temp_dir().join(format!(
            "ink-search-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|e| e.to_string())?
                .as_nanos()
        ));
        fs::create_dir(&temp).map_err(|e| e.to_string())?;
        let result = (|| {
            let input = temp.join("core.json");
            let output = temp.join("selection.json");
            fs::write(&input, module.bytes()?).map_err(|e| e.to_string())?;
            let tool = if let Some(path) = arg_value(args, "--search-tool")? {
                std::path::PathBuf::from(path)
            } else {
                verified_language::distribution::resource("planner/plan.py")?
            };
            let budget = arg_value(args, "--search-budget")?.unwrap_or_else(|| "4096".into());
            let python = arg_value(args, "--python")?.unwrap_or_else(|| "python3".into());
            let mut command = Command::new(&python);
            command
                .arg(&tool)
                .arg("--compiler")
                .arg(env::current_exe().map_err(|e| e.to_string())?)
                .arg("--core")
                .arg(&input)
                .arg("--snapshot")
                .arg(catalogue.as_ref().unwrap())
                .arg("--budget")
                .arg(budget)
                .arg("-o")
                .arg(&output);
            if let Some(cache) = arg_value(args, "--plan-cache")? {
                command.arg("--cache-dir").arg(cache);
                if let Some(context) = arg_value(args, "--plan-cache-context")? {
                    command.arg("--cache-context").arg(context);
                }
            }
            let result = command.output().map_err(|e| {
                format!(
                    "cannot start {python} for {}: {e}; use --python PATH",
                    tool.display()
                )
            })?;
            if !result.status.success() {
                return Err(format!(
                    "external search failed: {}",
                    String::from_utf8_lossy(&result.stderr)
                ));
            }
            eprintln!("{}", String::from_utf8_lossy(&result.stdout).trim());
            verified_language::optimisation::from_bytes(&read_bounded(
                output.to_str().ok_or("invalid output path")?,
                verified_language::registry::MAX_VIEW_BYTES,
            )?)
        })();
        let _ = fs::remove_dir_all(&temp);
        result?
    };
    verified_language::optimisation::check(&module, &package).map(Some)
}
fn planning_state(
    checked: &verified_language::planning::CheckedPlan,
) -> LangResult<serde_json::Value> {
    Ok(
        serde_json::json!({"source":checked.module().identity()?,"core":checked.module().json()?,
        "representation":checked.representation().map(|r|r.request()),
        "definition_choices":checked.representation().map(|r|r.definition().choices()),
        "definitions":checked.representation().map(|r|r.definition().reachable_executable_declarations()).transpose()?,
        "protocol":checked.protocol().map(|p|p.plan()),"protocol_capabilities":ink_core::protocol::capabilities(checked.module())?,"physical":checked.physical().map(|p|p.plan()),"properties":checked.properties().iter().map(|p|p.package()).collect::<Vec<_>>(),
        "resources":checked.resources().map(|r|r.plan()),"route":checked.route().map(|r|r.package()),
        "relations":checked.relations().map(|r|Ok::<_,String>(serde_json::json!({"package_sha256":verified_language::registry::identity(r.package())?,"source":r.package().input_core_sha256,"joins":r.package().joins.iter().map(|j|&j.name).collect::<Vec<_>>(),"projections":r.package().projections.len()}))).transpose()?,
        "maintained":checked.maintained().map(|v|Ok::<_,String>(serde_json::json!({"package_sha256":verified_language::registry::identity(v.package())?,"keeps":v.package().views.iter().map(|v|&v.keep).collect::<Vec<_>>()}))).transpose()?}),
    )
}
fn planning_capability(
    checked: &verified_language::planning::CheckedPlan,
    target: &str,
) -> LangResult<()> {
    let scratch = env::temp_dir().join(format!(
        "ink-capability-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos()
    ));
    fs::create_dir_all(&scratch).map_err(|e| e.to_string())?;
    let result = verified_language::compiled_plans::emit(checked, target, &scratch.join("program"));
    let _ = fs::remove_dir_all(scratch);
    result
}
/// `checked` is the admitted module of the program being built.
fn emit_state_rust(
    checked: &core::CheckedModule,
    selected: Option<&verified_language::optimisation::CheckedSelection>,
    args: &[String],
) -> LangResult<String> {
    let storage = state_table_storage(args)?;
    verified_language::build_cache::rust_source(checked, selected, storage)
}
fn emit_state_project_source(
    checked: &core::CheckedModule,
    selected: Option<&verified_language::optimisation::CheckedSelection>,
    storage: state_native::TableStorage,
) -> LangResult<state_native::ProjectSource> {
    verified_language::build_cache::rust_project(checked, selected, storage)
}
fn state_table_storage(args: &[String]) -> LangResult<state_native::TableStorage> {
    match arg_value(args, "--table-storage")?.as_deref() {
        None | Some("ordered") => Ok(state_native::TableStorage::Ordered),
        Some("indexed-slots") => Ok(state_native::TableStorage::IndexedSlots),
        _ => Err("--table-storage must be ordered or indexed-slots".into()),
    }
}
fn run(cache: Option<&mut verified_language::build_cache::Request>) -> LangResult<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str).unwrap_or("help");
    if verified_language::development::COMMANDS.contains(&cmd) { return verified_language::development::command(&args); }
    if cmd == "build-app" { return verified_language::application::command(&args[1..]); }
    if cmd == "emit-shader" { return verified_language::graphics::command(&args[1..]); }
    if cmd == "sandbox" { return verified_language::sandbox::command(&args[1..]); }
    if cmd == "registry" { return verified_language::package_registry::command(&args[1..]); }
    if cmd == "package" { return verified_language::packages::command(&args[1..]); }
    const OPTIONS: &[&str] = &[
        "--budget",
        "--plan",
        "--shader",
        "--graphics",
        "--registry",
        "--state-limit",
        "--planning-seconds",
        "--semantic-budget",
        "--semantic-seconds",
        "--recipe-workers",
        "--planning-effort",
        "--profile",
        "--workload",
        "--target-profile",
        "--measure-workload",
        "--measure-holdout",
        "--minimum-measured-gain-ppm",
        "--measure-processes",
        "--measure-timeout",
        "--reference-budget",
        "--evaluation-budget",
        "--data-images",
        "--js-metadata",
        "--input-receipt",
        "--measurement-mode",
        "--planning-cache",
        "--cargo",
        "--compiler",
        "--core",
        "--help",
        "--implementation",
        "--entry",
        "--functions",
        "--projection",
        "--lean",
        "--library",
        "--circuit",
        "--semantics",
        "--encoding",
        "--optimise",
        "--plan-cache",
        "--plan-cache-context",
        "--portable",
        "--proofs",
        "--python",
        "--replacement",
        "--restore",
        "--objective",
        "--data",
        "--budget",
        "--seed",
        "--holes",
        "--allow-equal",
        "--method",
        "--simplify",
        "--epochs",
        "--initial-state",
        "--freeze",
        "--freeze-roots",
        "--specialize-frozen",
        "--replay",
        "--roles",
        "--route",
        "--route-proof",
        "--search-budget",
        "--search-tool",
        "--select",
        "--selection",
        "--contract-proofs",
        "--termination-proofs",
        "--refinement-bodies",
        "--export-obligations",
        "--capture-sources",
        "--source-map",
        "--snapshot",
        "--snapshot-out",
        "--sorted-tables",
        "--state-out",
        "--physical-plan",
        "--representation",
        "--syntax-roles",
        "--table-storage",
        "--lowering",
        "--cpu",
        "--target",
        "--value-roles",
        "--version",
        "--view",
        "--wasm-abi",
        "--gpu-max-grouped-scalar-float-ops",
    ];
    for arg in &args {
        if arg.starts_with("--") && !OPTIONS.contains(&arg.as_str()) {
            return Err(format!("unknown option {arg}"));
        }
    }
    let gpu_limits = gpu_compile_limits(&args,cmd)?;
    use verified_language::javascript::MetadataEncoding;
    let js_metadata = match arg_value(&args, "--js-metadata")?.as_deref() {
        None => MetadataEncoding::Literal,
        Some(_) if cmd != "build" || arg_value(&args, "--target")?.as_deref() != Some("javascript") => {
            return Err("--js-metadata requires build --target javascript".into());
        }
        Some("literal") => MetadataEncoding::Literal,
        Some("parsed") => MetadataEncoding::Parsed,
        _ => return Err("--js-metadata must be literal or parsed".into()),
    };
    let input_receipt = args.iter().any(|arg| arg == "--input-receipt");
    if arg_value(&args,"--data-images")?.is_some() {
        if cmd != "build" || arg_value(&args,"--target")?.as_deref() != Some("javascript") {
            return Err("--data-images requires build --target javascript".into());
        }
        if args.iter().any(|arg| matches!(arg.as_str(), "--initial-state"|"--selection"|"--replacement"|"--implementation"|"--plan"|"--optimise"|"--route")) {
            return Err("--data-images currently requires an ordinary unchanged stateless module".into());
        }
    }
    if cmd=="build-libraries" {
        let packet=args.get(1).ok_or("build-libraries requires PACKET.json")?;
        let target=arg_value(&args,"--target")?.unwrap_or_else(||"javascript".into());
        if target!="javascript" {return Err("build-libraries currently supports only JavaScript".into());}
        let mut index=2;let mut flags=std::collections::BTreeSet::new();
        while index<args.len(){
            if !matches!(args[index].as_str(),"-o"|"--target") {return Err("build-libraries accepts only --target javascript and -o DIRECTORY".into());}
            if !flags.insert(&args[index]){return Err("build-libraries duplicate option".into());}
            if index+1>=args.len(){return Err("build-libraries option requires a value".into());}
            index+=2;
        }
        let output=arg_value(&args,"-o")?.ok_or("build-libraries requires -o DIRECTORY")?;
        println!("{}",verified_language::library_packets::emit(Path::new(packet),Path::new(&output))?);
        return Ok(());
    }
    if arg_value(&args, "--projection")?.is_some() && cmd != "emit-action-model" {
        return Err("--projection requires emit-action-model".into());
    }
    if cmd!="build-model" && (args.iter().any(|arg|arg=="--freeze"||arg=="--specialize-frozen")||arg_value(&args,"--freeze-roots")?.is_some()) {
        return Err("--freeze, --freeze-roots and --specialize-frozen require build-model".into());
    }
    if arg_value(&args,"--initial-state")?.is_some() && cmd!="build" {
        return Err("--initial-state is available only for build".into());
    }
    if args.iter().any(|arg|arg=="--replay") && cmd!="verify-model" {return Err("--replay requires verify-model".into());}
    if cmd=="verify-model" {
        if !(args.len()==2 || (args.len()==3 && args[2]=="--replay")){return Err("verify-model requires DIRECTORY [--replay]".into());}
        if args.iter().skip(1).any(|arg|arg.starts_with("--")&&arg!="--replay"){return Err("verify-model accepts only --replay".into());}
        let directory=args.get(1).ok_or("verify-model requires DIRECTORY")?;
        println!("{}",verified_language::training::verify_model(Path::new(directory),args.iter().any(|s|s=="--replay"))?);return Ok(());
    }
    if input_receipt && cmd != "run" {
        return Err("--input-receipt is available only for reference run".into());
    }
    if cmd == "--version" || cmd == "version" {
        println!("ink {} ({})", env!("CARGO_PKG_VERSION"), core::SEMANTICS);
        return Ok(());
    }
    if cmd == "doctor" {
        let python = arg_value(&args, "--python")?.unwrap_or_else(|| "python3".into());
        println!(
            "{}",
            serde_json::to_string_pretty(&verified_language::distribution::doctor(&python))
                .map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    if cmd == "compile" {
        let input = args.get(1).ok_or("compile requires SOURCE")?;
        let output = arg_value(&args, "-o")?.ok_or("compile requires -o OUTPUT")?;
        let target = arg_value(&args, "--target")?.unwrap_or_else(|| "rust".into());
        if let Some(packet) = arg_value(&args, "--plan")? {
            let module = if args.iter().any(|a| a == "--core") {
                core::CheckedModule::from_bytes(&read_bounded(input, core::MAX_BYTES)?)?
            } else {
                core::CheckedModule::from_source(source_with_evidence(input,&args)?)?
            };
            let package = verified_language::planning::from_bytes(&read_bounded(
                &packet, verified_language::registry::MAX_VIEW_BYTES)?)?;
            let plan = verified_language::planning::check(&module, &package)?;
            return verified_language::compiled_plans::emit_with_limits(&plan, &target, Path::new(&output), gpu_limits);
        }
        let knowledge = arg_value(&args, "--optimise")?
            .ok_or("compile requires --optimise KNOWLEDGE_DIRECTORY or --plan PACKET.json")?;
        let tool = verified_language::distribution::resource("planner/compile_plan.py")?;
        let python = arg_value(&args, "--python")?.unwrap_or_else(|| "python3".into());
        let mut command = Command::new(python);
        command
            .arg(tool)
            .arg("--compiler")
            .arg(env::current_exe().map_err(|e| e.to_string())?)
            .arg("--source")
            .arg(input)
            .arg("--knowledge-root")
            .arg(knowledge)
            .arg("--target")
            .arg(target)
            .arg("--emit")
            .arg(&output)
            .arg("-o")
            .arg(format!("{output}.planning.json"));
        for (flag, option) in [
            ("--search-budget", "--budget"),
            ("--state-limit", "--state-limit"),
            ("--planning-seconds", "--time-seconds"),
            ("--semantic-budget", "--semantic-budget"),
            ("--semantic-seconds", "--semantic-seconds"),
            ("--recipe-workers", "--recipe-workers"),
            ("--planning-effort", "--planning-effort"),
            ("--registry", "--registry"),
            ("--snapshot", "--snapshot"),
            ("--contract-proofs", "--contract-proofs"),
            ("--termination-proofs", "--termination-proofs"),
            ("--profile", "--profile"),
            ("--workload", "--workload"),
            ("--target-profile", "--target-profile"),
            ("--measure-workload", "--measure-workload"),
            ("--measure-holdout", "--measure-holdout"),
            ("--minimum-measured-gain-ppm", "--minimum-measured-gain-ppm"),
            ("--measure-processes", "--measure-processes"),
            ("--measure-timeout", "--measure-timeout"),
            ("--reference-budget", "--reference-budget"),
            ("--measurement-mode", "--measurement-mode"),
            ("--planning-cache", "--cache"),
        ] {
            if let Some(value) = arg_value(&args, flag)? {
                command.arg(option).arg(value);
            }
        }
        if args.iter().any(|a| a == "--core") {
            command.arg("--core");
        }
        let result = command.output().map_err(|e| e.to_string())?;
        if !result.status.success() {
            return Err(format!(
                "compiled planning failed: {}",
                String::from_utf8_lossy(&result.stderr)
            ));
        }
        println!("{}", String::from_utf8_lossy(&result.stdout).trim());
        return Ok(());
    }
    if cmd == "module-limits" {
        use verified_language::modules::ModuleLimits;
        println!("{}",serde_json::json!({"development":ModuleLimits::DEVELOPMENT,"restricted":ModuleLimits::RESTRICTED,
            "expanded_bytes":syntax::MAX_SOURCE_BYTES,"tokens_per_file":syntax::MAX_SOURCE_TOKENS,
            "executable_bytes":core::MAX_BYTES,"declarations":core::MAX_DECLARATIONS}));
        return Ok(());
    }
    if cmd == "modules" {
        let path = args.get(1).ok_or("modules requires SOURCE")?;
        let loaded = verified_language::modules::load(path)?;
        let output = serde_json::json!({"entry":loaded.files[0].module,"files":loaded.files.iter().map(|f|serde_json::json!({"path":f.path,"module":f.module,"sha256":f.sha256})).collect::<Vec<_>>()});
        println!(
            "{}",
            serde_json::to_string_pretty(&output).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    if cmd == "plan-session" {
        let input = args.get(1).ok_or("plan-session requires CORE.json")?;
        let module = core::CheckedModule::from_bytes(&read_bounded(input, core::MAX_BYTES)?)?;
        let mut checker = verified_language::planning::Checker::new(module);
        let target = arg_value(&args, "--target")?;
        use std::io::{BufRead, Write};
        let stdin = std::io::stdin();
        let mut input = stdin.lock();
        println!("{}", serde_json::json!({"ready":true}));
        std::io::stdout().flush().map_err(|e| e.to_string())?;
        loop {
            let mut line = Vec::new();
            let count = input
                .by_ref()
                .take((verified_language::registry::MAX_VIEW_BYTES + 1) as u64)
                .read_until(b'\n', &mut line)
                .map_err(|e| e.to_string())?;
            if count == 0 {
                break;
            }
            if count > verified_language::registry::MAX_VIEW_BYTES {
                return Err("plan session request byte limit".into());
            }
            let result = (|| {
                let packet=verified_language::planning::from_bytes(&line)?;
                let checked = checker.check(&packet)?;
                let capability =
                    target
                        .as_ref()
                        .map(|target| match planning_capability(&checked, target) {
                            Ok(()) => serde_json::json!({"emittable":true}),
                            Err(reason) => serde_json::json!({"emittable":false,"reason":reason}),
                        });
                Ok::<_, String>(
                    serde_json::json!({"status":"checked","request_sha256":verified_language::planning::wire_identity(&line)?,"plan_sha256":verified_language::planning::identity(&packet)?,"state":planning_state(&checked)?,"reused_steps":checker.reused_steps(),"capability":capability}),
                )
            })();
            println!(
                "{}",
                match result {
                    Ok(value) => value,
                    Err(error) => serde_json::json!({"error":error}),
                }
            );
            std::io::stdout().flush().map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    if cmd == "selection-session" {
        if args.len() != 3 {
            return Err("selection-session requires CORE.json VIEW.json".into());
        }
        let module = core::CheckedModule::from_bytes(&read_bounded(&args[1], core::MAX_BYTES)?)?;
        let catalogue = serde_json::from_slice(&read_bounded(&args[2], 16_000_000)?)
            .map_err(|e| e.to_string())?;
        let mut checker =
            verified_language::optimisation::SelectionChecker::new(module, catalogue)?;
        use std::io::{BufRead, Write};
        let stdin = std::io::stdin();
        let mut reader = stdin.lock();
        println!("{}", serde_json::json!({"ready":true,"incremental":true}));
        std::io::stdout().flush().map_err(|e| e.to_string())?;
        for _ in 0..4098 {
            let mut line = Vec::new();
            let count = reader
                .by_ref()
                .take(16_000_001)
                .read_until(b'\n', &mut line)
                .map_err(|e| e.to_string())?;
            if count == 0 {
                break;
            }
            if count > 16_000_000 {
                return Err("checker session request byte limit".into());
            }
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Admission {
                admit: verified_language::registry::Bundle,
            }
            if let Ok(admission) = serde_json::from_slice::<Admission>(&line) {
                let response = match checker.extend(admission.admit) {
                    Ok(added) => serde_json::json!({"admitted":true,"added":added}),
                    Err(error) => serde_json::json!({"admitted":false,"error":error}),
                };
                println!("{response}");
                std::io::stdout().flush().map_err(|e| e.to_string())?;
                continue;
            }
            let result =
                serde_json::from_slice::<Vec<verified_language::optimisation::Site>>(&line)
                    .map_err(|e| e.to_string())
                    .and_then(|apps| checker.check(apps));
            println!(
                "{}",
                match result {
                    Ok(s) => serde_json::json!({"checked":true,"evidence":s.evidence()}),
                    Err(e) => serde_json::json!({"checked":false,"error":e}),
                }
            );
            std::io::stdout().flush().map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    if cmd == "knowledge-check" {
        if args.len() != 3 {
            return Err("knowledge-check requires CORE.json VIEW.json".into());
        }
        let module = core::CheckedModule::from_bytes(&read_bounded(&args[1], core::MAX_BYTES)?)?;
        let bundle=verified_language::registry::from_bytes(&read_bounded(
            &args[2], verified_language::registry::MAX_VIEW_BYTES)?)?;
        let checked = verified_language::registry::CheckedBundle::check(&bundle)?;
        let entries = checked.verify(module.program())?;
        println!(
            "{}",
            serde_json::json!({"status":"checked","snapshot_sha256":checked.snapshot_id(),"entries":entries})
        );
        return Ok(());
    }
    if cmd == "check-boolean-verdict" {
        let input = args
            .get(1)
            .ok_or("check-boolean-verdict requires THEOREM.json --lean PATH -o CERTIFICATE.lean")?;
        let bytes = read_bounded(input, 1_000_000)?;
        let obj: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        let params: Vec<(String, syntax::Type)> =
            serde_json::from_value(obj["params"].clone()).map_err(|e| e.to_string())?;
        let from: syntax::Expr =
            serde_json::from_value(obj["from"].clone()).map_err(|e| e.to_string())?;
        let to: syntax::Expr =
            serde_json::from_value(obj["to"].clone()).map_err(|e| e.to_string())?;
        let proof: verified_language::equality::Proof =
            serde_json::from_value(obj["proof"].clone()).map_err(|e| e.to_string())?;
        verified_language::equality::verify(&params, &from, &to, &proof)?;
        let output = arg_value(&args, "-o")?.ok_or("provide -o CERTIFICATE.lean")?;
        let lean = arg_value(&args, "--lean")?.unwrap_or_else(|| "lean".into());
        let python = arg_value(&args, "--python")?.unwrap_or_else(|| "python3".into());
        let tool =
            verified_language::distribution::resource("knowledge/producers/boolean_verdict.py")?;
        let mut producer = Command::new(python)
            .arg(tool)
            .arg("-")
            .arg("-o")
            .arg(&output)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        // Translate exactly the bytes checked above, without reopening the input.
        use std::io::Write;
        producer
            .stdin
            .take()
            .ok_or("producer stdin")?
            .write_all(&bytes)
            .map_err(|e| e.to_string())?;
        let generated = producer.wait_with_output().map_err(|e| e.to_string())?;
        if !generated.status.success() {
            return Err(String::from_utf8_lossy(&generated.stderr).into());
        }
        let checked = Command::new(&lean)
            .arg(&output)
            .output()
            .map_err(|e| format!("cannot run Lean: {e}"))?;
        if !checked.status.success() {
            return Err(format!(
                "independent Lean verdict failed: {}{}",
                String::from_utf8_lossy(&checked.stdout),
                String::from_utf8_lossy(&checked.stderr)
            ));
        }
        let report: serde_json::Value =
            serde_json::from_slice(&generated.stdout).map_err(|e| e.to_string())?;
        println!(
            "{}",
            serde_json::json!({"status":"checked","scope":"Boolean equality only; translator and source correspondence are not verified","identity":report,"lean":lean,"axioms":String::from_utf8_lossy(&checked.stdout)})
        );
        return Ok(());
    }
    if cmd == "check-selection" {
        if args.len() != 3 {
            return Err("check-selection requires CORE.json PACKAGE.json".into());
        }
        let module = core::CheckedModule::from_bytes(&read_bounded(&args[1], core::MAX_BYTES)?)?;
        let package=verified_language::optimisation::from_bytes(&read_bounded(
            &args[2], verified_language::registry::MAX_VIEW_BYTES)?)?;
        let selected = verified_language::optimisation::check(&module, &package)?;
        println!(
            "{}",
            serde_json::to_string(selected.evidence()).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    if cmd == "check-source-route" {
        if args.len() != 3 && args.len() != 5 {
            return Err(
                "check-source-route requires CORE.json ROUTING.json [--route-proof EVIDENCE.json]"
                    .into(),
            );
        }
        let module = core::CheckedModule::from_bytes(&read_bounded(&args[1], core::MAX_BYTES)?)?;
        let package: verified_language::source_routing::Package =
            serde_json::from_slice(&read_bounded(&args[2], 16_000_000)?)
                .map_err(|e| e.to_string())?;
        let checked = if let Some(file) = arg_value(&args, "--route-proof")? {
            let evidence =
                serde_json::from_slice::<verified_language::source_routing::Equivalence>(
                    &read_bounded(&file, 16_000_000)?,
                )
                .map_err(|e| e.to_string())?;
            verified_language::source_routing::check_equivalent(&module, &package, &evidence)?
        } else {
            verified_language::source_routing::check(&module, &package)?
        };
        println!(
            "{}",
            serde_json::json!({"status":"checked", "semantics":package.semantics,"core_sha256":package.input_core_sha256,"entry":package.entry,"stages":package.stages,"stage_types":checked.stage_types(),"scope":"checked pure source call composition; target availability, physical transport, host failures and code generation remain trusted"})
        );
        return Ok(());
    }
    if cmd == "check-route" {
        if args.len() != 3 {
            return Err("check-route requires LOCK.json ROUTING.json".into());
        }
        let bundle = verified_language::library::bundle(Path::new(&args[1]))?;
        let package: verified_language::routing::Package =
            serde_json::from_slice(&read_bounded(&args[2], 16_000_000)?)
                .map_err(|e| e.to_string())?;
        let checked = verified_language::routing::check(&bundle, &package)?;
        println!(
            "{}",
            serde_json::json!({"status":"checked", "semantics":verified_language::routing::SEMANTICS,"bundle_sha256":package.bundle_sha256,"entry":package.entry,"stages":package.stages,"stage_sorts":checked.stage_sorts(),"result":checked.result(),"scope":"pure mathematical composition only; physical bridges, scheduling and backend execution remain trusted; placement labels do not establish availability or performance"})
        );
        return Ok(());
    }
    if cmd == "emit-machine" {
        let lock = args.get(1).ok_or("emit-machine requires LOCK.json")?;
        let package = args.get(2).ok_or("emit-machine requires PACKAGE.json")?;
        if args.len() != 5 || args[3] != "-o" {
            return Err("emit-machine requires exactly -o SOURCE.rs".into());
        }
        let bundle = verified_language::library::bundle(Path::new(lock))?;
        let package: verified_language::machine::Package =
            serde_json::from_slice(&read_bounded(package, 16_000_000)?)
                .map_err(|e| e.to_string())?;
        let emitted = verified_language::machine::emit(&bundle, &package)?;
        write(&args[4], &emitted.source)?;
        println!(
            "{}",
            serde_json::to_string(&emitted.evidence).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    if cmd == "emit-definition" {
        let path = args.get(1).ok_or("emit-definition requires LOCK.json")?;
        let exports = args.get(2).ok_or("emit-definition requires EXPORTS.json")?;
        let mut options = std::collections::BTreeSet::new();
        let pairs = args[3..].chunks_exact(2);
        if !pairs.remainder().is_empty() {
            return Err("emit-definition requires a value for each option".into());
        }
        for pair in pairs {
            if !matches!(pair[0].as_str(), "-o" | "--select") || !options.insert(&pair[0]) {
                return Err("unknown or duplicate emit-definition option".into());
            }
        }
        let exports: Vec<String> =
            serde_json::from_slice(&read_bounded(exports, 64_000)?).map_err(|e| e.to_string())?;
        let bundle = verified_language::library::bundle(Path::new(path))?;
        let selection: Option<verified_language::definition_native::SelectionPackage> =
            arg_value(&args, "--select")?
                .map(|path| {
                    serde_json::from_slice(&read_bounded(&path, 16_000_000)?)
                        .map_err(|e| e.to_string())
                })
                .transpose()?;
        let emission = verified_language::definition_native::emit_selected(
            &bundle,
            &exports,
            selection.as_ref(),
        )?;
        let output = arg_value(&args, "-o")?.ok_or("missing -o")?;
        write(&output, &emission.source)?;
        println!(
            "{}",
            serde_json::to_string(&emission.receipt).map_err(|e| e.to_string())?
        );
        return Ok(());
    }

    if cmd == "bitvector-obligation" {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Goal {
            params: Vec<(String, verified_language::logic::Sort)>,
            conditions: Vec<verified_language::logic::Equation>,
            from: verified_language::logic::Term,
            to: verified_language::logic::Term,
        }
        let path = args
            .get(1)
            .ok_or("bitvector-obligation requires GOAL.json")?;
        let mut bytes = Vec::new();
        fs::File::open(path)
            .map_err(|e| e.to_string())?
            .take(4_000_001)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 4_000_000 {
            return Err("bitvector goal exceeds 4 MB".into());
        }
        let goal: Goal = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        let context = if let Some(path) = arg_value(&args, "--library")? {
            verified_language::library::load(Path::new(&path))?.context
        } else {
            verified_language::logic::Context::default()
        };
        let encoding = match arg_value(&args, "--circuit")?.as_deref() {
            None | Some("literal-v1") => verified_language::bitproof::Encoding::LiteralV1,
            Some("shared-v2") => verified_language::bitproof::Encoding::SharedV2,
            Some("shared-select-v3") => verified_language::bitproof::Encoding::SharedSelectV3,
            _ => return Err("unsupported bit circuit encoding".into()),
        };
        let problem = context.bitvector_problem_with_encoding(
            &goal.params, &goal.conditions, &goal.from, &goal.to, encoding,
        )?;
        let output = arg_value(&args, "-o")?.ok_or("missing -o")?;
        write(
            &output,
            &serde_json::to_string(&problem).map_err(|e| e.to_string())?,
        )?;
        println!("wrote {output}; solver output requires a checked hinted-RUP certificate");
        return Ok(());
    }
    if cmd == "semantic-bitvector-obligation" {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Goal {
            params:verified_language::semantic::Env,
            conditions:Vec<verified_language::laws::Equation>,
            from:verified_language::semantic::Term,
            to:verified_language::semantic::Term,
        }
        let path=args.get(1).ok_or("semantic-bitvector-obligation requires SOURCE GOAL.json")?;
        let goal_path=args.get(2).ok_or("semantic-bitvector-obligation requires GOAL.json")?;
        let module=if args.iter().any(|a|a=="--core"){
            core::CheckedModule::from_bytes(&read_bounded(path,core::MAX_BYTES)?)?
        }else{core::CheckedModule::from_source(source(path)?)?};
        let goal:Goal=serde_json::from_slice(&read_bounded(goal_path,4_000_000)?).map_err(|e|e.to_string())?;
        if goal.params.len()>128 || goal.conditions.len()>128{return Err("semantic bit obligation parameter/condition limit".into());}
        let semantics=match arg_value(&args,"--semantics")?.as_deref().unwrap_or("opaque-v1") {
            "opaque-v1"=>verified_language::laws::BitVectorSemantics::OpaqueV1,
            "fixed-words-v2"=>verified_language::laws::BitVectorSemantics::FixedWordsV2,
            "fixed-scalars-v3"=>verified_language::laws::BitVectorSemantics::FixedScalarsV3,
            "fixed-scalars-v4"=>verified_language::laws::BitVectorSemantics::FixedScalarsV4,
            "fixed-counts-v5"=>verified_language::laws::BitVectorSemantics::FixedCountsV5,
            _=>return Err("unknown source bit circuit semantics".into()),
        };
        let encoding=match arg_value(&args,"--encoding")?.as_deref().unwrap_or("literal-v1") {
            "literal-v1"=>verified_language::bitproof::Encoding::LiteralV1,
            "shared-v2"=>verified_language::bitproof::Encoding::SharedV2,
            "shared-select-v3"=>verified_language::bitproof::Encoding::SharedSelectV3,
            _=>return Err("unknown bit circuit encoding".into()),
        };
        let problem=verified_language::laws::bitvector_problem_with_encoding(module.program(),&goal.params,&goal.conditions,&verified_language::laws::Equation{from:goal.from,to:goal.to},semantics,encoding)?;
        let output=arg_value(&args,"-o")?.ok_or("missing -o")?;
        write(&output,&serde_json::to_string(&problem).map_err(|e|e.to_string())?)?;
        println!("{}",serde_json::json!({"status":"unproved","source":module.identity()?,"conditions":goal.conditions.len(),"scope":"Typed scalar circuit only; rewrite admission requires certificate replay."}));
        return Ok(());
    }
    if cmd == "law-bitvector-obligation" {
        let path=args.get(1).ok_or("law-bitvector-obligation requires SOURCE LAW_NAME")?;
        let name=args.get(2).ok_or("law-bitvector-obligation requires LAW_NAME")?;
        let bytes=read_bounded(path,1_000_000)?;
        let text=std::str::from_utf8(&bytes).map_err(|e|e.to_string())?;
        let obligation=verified_language::law_author::source_bitvector_obligation(syntax::parse_law_source(text)?,name)?;
        let output=arg_value(&args,"-o")?.ok_or("missing -o")?;
        write(&output,&serde_json::to_string(&obligation.problem).map_err(|e|e.to_string())?)?;
        println!("{}",serde_json::json!({"status":"unproved","law":name,"conditions":obligation.condition_count,"output":output,"scope":"Source meanings elaborated; equality requires independent hinted-RUP replay through emit-laws."}));
        return Ok(());
    }
    if cmd == "emit-laws" {
        let path = args
            .get(1)
            .ok_or("emit-laws requires an external theorem SOURCE")?;
        let bytes = read_bounded(path, 1_000_000)?;
        let text = std::str::from_utf8(&bytes).map_err(|e| e.to_string())?;
        let source = syntax::parse_law_source(text)?;
        let proofs = arg_value(&args, "--proofs")?
            .map(|p| {
                read_bounded(&p, 4_000_000)
                    .and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string()))
            })
            .transpose()?
            .unwrap_or_default();
        let deps = arg_value(&args, "--view")?
            .map(|p| {
                read_bounded(&p, verified_language::registry::MAX_VIEW_BYTES)
                    .and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string()))
            })
            .transpose()?;
        let authored =
            verified_language::law_author::compile_source(source, proofs, deps.as_ref())?;
        let output = arg_value(&args, "-o")?.ok_or("emit-laws requires -o BUNDLE.json")?;
        write(
            &output,
            &serde_json::to_string_pretty(&authored.bundle).map_err(|e| e.to_string())?,
        )?;
        println!(
            "{}",
            serde_json::json!({"status":"checked","names":authored.names,"snapshot":authored.bundle.snapshot,"scope":"External laws (law and rewrite declarations) checked by the semantic law kernel; source declarations do not grant optimisation authority."})
        );
        return Ok(());
    }
    if cmd == "project-library" {
        let path = args.get(1).ok_or("project-library requires LOCK.json")?;
        let roots_path = args.get(2).ok_or("project-library requires ROOTS.json")?;
        let roots: Vec<String> = serde_json::from_slice(&read_bounded(roots_path, 64_000)?)
            .map_err(|e| e.to_string())?;
        let bundle = verified_language::library::bundle(Path::new(path))?;
        let projected = verified_language::library::project(&bundle, &roots)?;
        let output = arg_value(&args, "-o")?.ok_or("missing -o")?;
        write(
            &output,
            &serde_json::to_string_pretty(&projected).map_err(|e| e.to_string())?,
        )?;
        println!("wrote {output}; checked dependency selection, not optimization admission");
        return Ok(());
    }
    if cmd == "verify-library" {
        let path = args.get(1).ok_or("verify-library requires LOCK.json")?;
        let library = verified_language::library::load(std::path::Path::new(path))?;
        println!(
            "{}",
            serde_json::json!({"status":"verified","semantics":library.lock.semantics,"roots":library.lock.objects,"closure":library.closure,"scope":"first-order inductive mathematical definitions and theorems; source compilation requires separate --implementation correspondence proof"})
        );
        return Ok(());
    }

    if cmd == "help" || cmd == "--help" {
        println!("{}",verified_language::development::HELP);
        println!("ink sandbox status | inspect ARCHIVE [--isolated] | run ARCHIVE POLICY CALLS [--isolated] [--state SAVE] [--record TRACE] | replay ARCHIVE POLICY TRACE [--isolated] | bench ARCHIVE POLICY CALLS [--isolated] [--repeat N]");
        println!("ink sandbox worker --stdio   (private binary protocol for trusted hosts)");
        println!("ink sandbox export-guest -o FILE.wasm   (for trusted release builders)");
        println!("ink sandbox doctor [--memory-mib N]   (check native worker isolation)");
        println!("ink sandbox generate PLAN --bind LAYER ARCHIVE POLICY ... [--workers N] [--isolated] [--budget CELLS] [--resume FILE SHA256] [--save NEW_FILE] [--trust FILE --cache DIR (--source URL_OR_DIR | --offline)]");
        println!("ink sandbox compose PLAN --bind ID ARCHIVE POLICY ... [--isolated] [--budget LIMITS] [--input JSON [--state SAVE]] [--trust FILE --cache DIR (--source URL_OR_DIR | --offline)]");
        println!("ink sandbox plan PLAN --api ID FILE.inki ... [--isolated] [--dependency FILE.inki ...] [--pin NEW_PLAN]");
        println!("ink registry help  (signed catalogs, publishing, revocation, verification and mirroring)");
        println!("ink package lock|check|api|pack|publish DIR [--registry DIR] [-o FILE]\nink package compare OLD.inki NEW.inki\nink module-limits");
        println!("ink compile SOURCE --optimise KNOWLEDGE_DIRECTORY [--snapshot SNAPSHOT.json] --target rust|javascript|rust-wasm|wgpu|webgpu -o OUTPUT\nink compile SOURCE --plan PACKET.json --target TARGET -o OUTPUT\nink build SOURCE --plan PACKET.json --target rust -o DIRECTORY\nink check-plan SOURCE PACKET.json [--core]\nink --version\nink doctor [--python PATH]\nink explain SOURCE [--core] [--selection PACKAGE.json | --optimise SNAPSHOT.json]\nink modules SOURCE");
        println!("ink check-boolean-verdict THEOREM.json --lean PATH -o CERTIFICATE.lean");
        println!("ink emit-contract-obligations SOURCE -o OBLIGATIONS.json\nink check-contract-proof-stream SOURCE [--export-obligations FILE.json] (bounded NDJSON authoring attempts)\nink check-contracts SOURCE [--contract-proofs EVIDENCE.json]\nAll source build/execution commands accept --contract-proofs EVIDENCE.json.");
        println!("ink emit-termination-obligations SOURCE -o GOALS.json\nink check-termination SOURCE --termination-proofs BUNDLE.json\nSource compilation/execution accepts --termination-proofs BUNDLE.json; measures grant no authority without checked evidence.");
        println!("ink emit-laws THEOREMS.ink [--proofs EVIDENCE.json] [--view DEPENDENCIES.json] -o BUNDLE.json");
        println!("ink law-bitvector-obligation THEOREMS.ink LAW_NAME -o CNF.json\nExported scalar obligations remain unproved until emit-laws replays a hinted-RUP certificate.");
        println!("ink semantic-bitvector-obligation SOURCE GOAL.json [--core] [--semantics opaque-v1|fixed-words-v2|fixed-scalars-v3|fixed-scalars-v4|fixed-counts-v5] [--encoding literal-v1|shared-v2|shared-select-v3] -o CNF.json");
        println!("ink emit-semantic SOURCE [--core] -o SUBJECT.json\nink check-selection CORE.json PACKAGE.json\nExecution, lowering and core emission accept --optimise KNOWLEDGE_DIRECTORY or SNAPSHOT.json (external search) or --selection PACKAGE.json (checked replay). Optional --search-tool PATH, --search-budget N, --python PATH and --plan-cache DIRECTORY [--plan-cache-context FILE]. INK_DISTRIBUTION locates an optional installed tool bundle.");
        println!("{}", verified_language::application::HELP);
        println!("ink emit-shader SOURCE [--target wgsl|webgl2|spirv|msl|hlsl] [--source-map] -o DIRECTORY\nink build-render SOURCE FUNCTION [--graphics SOURCE | --shader SHADER.wgsl] [--source-map] -o DIRECTORY\nink check-representation SOURCE REQUEST.json\nink emit-representation SOURCE REQUEST.json [--target rust|rust-packed|rust-memo|javascript|wasm32|rust-wasm|rust-wasm-packed|rust-wasm-memo|wgpu|webgpu] -o OUTPUT\nink execute-representation SOURCE REQUEST.json SCRIPT.json [--restore SNAPSHOT] [--snapshot-out SNAPSHOT] (compiles standalone Rust; requires Cargo; script supports call and portable migrate steps)");
        println!("ink check-source-route CORE.json ROUTING.json\nink emit-action-model SOURCE -o MODEL.json [--projection legacy|structural-v2] (restricted whole-action transition projection)\nink emit-function-model SOURCE --functions NAME[,NAME...] -o MODEL.json [--core]");
        println!("ink emit-source-syntax SOURCE --roles ROLES.json -o EXPECTED.json\nink check-source-syntax SOURCE --roles ROLES.json --view VIEW.json (complete code-data binding only)");
        println!("ink check-action-values SOURCE --syntax-roles SYNTAX.json --value-roles VALUES.json --view VIEW.json\nink emit-action-values SOURCE ACTION ARGS.json --syntax-roles SYNTAX.json --value-roles VALUES.json --view VIEW.json -o IMAGE.json (typed value data only)");
        println!("ink emit-machine LOCK.json PACKAGE.json -o SOURCE.rs");
        println!(
            "ink emit-definition LOCK.json EXPORTS.json [--select PACKAGE.json] -o DEFINITION.rs"
        );
        println!("ink emit-core SOURCE -o CORE.json [--capture-sources INPUTS.json]\nink check-core CORE.json\nink emit-parameter-loans SOURCE [--core] -o PLAN.json (admissible immutable Rust helper parameters)\nink extend-core SOURCE REQUEST.json [--core] -o CORE.json\nink emit-actions SOURCE -o ACTIONS.json\nink check-actions SOURCE ACTIONS.json\nink emit-effects SOURCE -o EFFECTS.json\nink check-effects SOURCE EFFECTS.json\nink emit-access SOURCE -o ACCESS.json\nink check-access SOURCE ACCESS.json\nExecution/lowering commands also accept --core to read a checked CORE.json instead of source.\nChecked replacement packages: build ... --replacement PACKAGE.json");
        println!("ink verify-model DIRECTORY [--replay] (verify bindings; optionally replay training)\nink build-model SOURCE TRACE.json [--restore MODEL.snapshot] [--freeze | --freeze-roots A,B] [--specialize-frozen] --target TARGET -o NEW_DIRECTORY (train and publish; optionally bind immutable roots and withdraw their writers)\nink train SOURCE TRACE.json [--restore MODEL.snapshot] -o MODEL.snapshot (offline authored learning; complete-state resume)
ink train SOURCE --objective NAME --data DATA.json [--method coordinate|relaxed] [--holes A,B] [--budget N] [--seed N] [--restore MODEL.snapshot] -o MODEL.snapshot (fit learn holes; also writes MODEL.snapshot.trace.json for build-model)\nink emit-holes SOURCE [-o HOLES.json] (learn hole parameter layout for hosts)\nink learn-rows SOURCE [--restore MODEL.snapshot] (learned parameters as keyed rows)\nink gate-edit SOURCE EDIT.json --objective NAME --data DATA.json [--restore MODEL.snapshot] [--allow-equal] -o MODEL.snapshot (admit a row edit only if the exact objective improves)\nink emit-circuit SOURCE FUNCTION [--restore MODEL.snapshot] -o CIRCUIT.json (exact affine/ReLU/ReGLU circuit of a finite function, checked on every input)\nink emit-mir SOURCE [--simplify] [-o MIR.json] (typed dataflow IR with effect order, placement and schedules)\nink train-circuit SOURCE FUNCTION --data EXAMPLES.json [--restore MODEL.snapshot] [--epochs N] [--seed N] -o EDIT.json (fit learn-hole tables by gradient through the function's exact circuit; writes a row edit for gate-edit)\nink emit-tasks SOURCE [-o TASKS.json] (effect and task manifest for hosts)\nink replay-task SOURCE TRACE.json [--restore SNAPSHOT] [--snapshot-out SNAPSHOT] [--portable] (re-run a recorded task trace sequentially and check it)\nink check SOURCE\nink execute SOURCE SCRIPT.json [--restore SNAPSHOT] [--snapshot-out SNAPSHOT] [--portable]\nink run SOURCE FUNCTION ARGS.json [--evaluation-budget N] [--input-receipt] (reference input identity and value; budget 1..10000000000; default100000000)\nink build SOURCE [--initial-state MODEL.snapshot] [--target native|wasm32|rust|javascript|webgpu] [--js-metadata literal|parsed] [--cpu x86-64-v3|native] -o OUTPUT (native and wasm32 use typed Rust; wasm32 uses SIMD; INK_WASM_OPT=wasm-opt runs binaryen)\nink build-libraries PACKET.json [--target javascript] -o DIRECTORY (checked immutable links between separately emitted libraries)\nink emit-state SOURCE -o DIRECTORY [--wasm-abi] [--table-storage ordered|indexed-slots]\nink check-representation SOURCE REQUEST.json\nink verify-library LOCK.json");

        return Ok(());
    }
    let path = args.get(1).ok_or("missing source path")?;
    let capture_path = arg_value(&args, "--capture-sources")?;
    if capture_path.is_some() && (cmd != "emit-core" || args.iter().any(|arg|
        ["--core", "--optimise", "--selection"].contains(&arg.as_str()))) {
        return Err("--capture-sources requires literal emit-core from source".into());
    }
    let source_map=args.iter().any(|a|a=="--source-map");
    if source_map&&(!matches!(cmd,"build"|"build-render")||args.iter().any(|a|a=="--core")) {
        return Err("--source-map requires build or build-render from source".into());
    }
    let mut captured_files = None;
    let mut render_graphics = None;
    if cmd != "build-render" && args.iter().any(|arg| arg == "--graphics") {
        return Err("--graphics requires build-render or build-app".into());
    }
    let mut source_types = verified_language::modules::SourceTypeNames::default();
    let mut decoded_input_identity = None;
    // A source-only check can finish admission while the linker still
    // knows the paths and declaration locations. Options that attach or
    // transform evidence must continue to check the resulting program.
    let plain_check = cmd == "check" && args.len() == 2;
    let mut p = if cmd == "check-core" || args.iter().any(|arg| arg == "--core") {
        let checked = core::CheckedModule::from_bytes(&read_bounded(path, core::MAX_BYTES)?)?;
        if input_receipt { decoded_input_identity = Some(checked.identity()?); }
        checked.into_program()
    } else {
        let loaded = if plain_check {
            verified_language::modules::load_checked(Path::new(path))?.0
        } else if cmd == "emit-termination-obligations" || arg_value(&args, "--termination-proofs")?.is_some() {
            verified_language::modules::load_for_termination(path)?
        } else {
            verified_language::modules::load(path)?
        };
        if cmd == "run" && loaded.package_exports.as_ref().is_some_and(|set| args.get(2).is_some_and(|n| !set.contains(n))) {
            return Err("function is private to its package".into());
        }
        if capture_path.is_some() || source_map {
            captured_files = Some(loaded.files);
        }
        if cmd == "build-render" { render_graphics = loaded.graphics; }
        source_types = loaded.type_names;
        loaded.program
    };
    if let Some(file)=arg_value(&args,"--termination-proofs")? {
        p.termination.knowledge=Some(serde_json::from_slice(&read_bounded(&file,verified_language::registry::MAX_VIEW_BYTES)?).map_err(|e|e.to_string())?);
        decoded_input_identity = None;
    }
    if let Some(file)=arg_value(&args,"--contract-proofs")? {
        let evidence=serde_json::from_slice(&read_bounded(&file,verified_language::registry::MAX_VIEW_BYTES)?).map_err(|e|e.to_string())?;
        verified_language::contracts::attach(&mut p,evidence)?;
        decoded_input_identity = None;
    }
    if cmd=="emit-termination-obligations" {
        let output=arg_value(&args,"-o")?.ok_or("emit-termination-obligations requires -o FILE.json")?;
        let goals=verified_language::termination::obligations(&p)?;
        write(&output,&serde_json::to_string_pretty(&serde_json::json!({"schema":1,"semantics":verified_language::termination::SEMANTICS,"source":verified_language::termination::subject_identity(&p)?,"obligations":goals})).map_err(|e|e.to_string())?)?;
        println!("wrote {output}; every recursive call requires a checked certificate");return Ok(());
    }
    if cmd=="check-termination" {
        verified_language::termination::check(&p)?;
        println!("checked universal descent; source contracts still require their own admission");return Ok(());
    }
    if let Some(file)=arg_value(&args,"--refinement-bodies")? {
        if !["emit-contract-obligations","check-contract-proof","check-contract-proof-stream"].contains(&cmd){return Err("refinement bodies are an authoring input; use checked selection to execute".into());}
        let bodies=serde_json::from_slice(&read_bounded(&file,core::MAX_BYTES)?).map_err(|e|e.to_string())?;
        p=verified_language::contracts::prepare(&core::CheckedModule::from_source(p)?,&bodies)?;
    }
    if cmd == "check-contract-proof-stream" {
        use std::io::{BufRead, Write};
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Attempt {
            name: String,
            proof: serde_json::Value,
            knowledge: Option<verified_language::registry::Bundle>,
        }
        let mut context = verified_language::contracts::ProofContext::new(&p)?;
        let identity = context.source_identity()?;
        if let Some(path) = arg_value(&args, "--export-obligations")? {
            write(&path, &serde_json::to_string_pretty(&context.export_obligations()?)
                .map_err(|e| e.to_string())?)?;
        }
        let input = std::io::stdin();
        let mut input = input.lock();
        let output = std::io::stdout();
        let mut output = output.lock();
        writeln!(
            output,
            "{}",
            serde_json::json!({"status":"ready","source_sha256":identity})
        )
        .map_err(|e| e.to_string())?;
        output.flush().map_err(|e| e.to_string())?;
        loop {
            let mut bytes = Vec::new();
            let size = (&mut input)
                .take((verified_language::registry::MAX_VIEW_BYTES + 1) as u64)
                .read_until(b'\n', &mut bytes)
                .map_err(|e| e.to_string())?;
            if size == 0 {
                break;
            }
            if size > verified_language::registry::MAX_VIEW_BYTES {
                return Err("contract proof request byte limit".into());
            }
            let answer = match serde_json::from_slice::<Attempt>(&bytes) {
                Ok(attempt) => {
                    match context.check(&attempt.name, attempt.proof, attempt.knowledge.as_ref()) {
                        Ok(()) => serde_json::json!({"status":"checked","name":attempt.name}),
                        Err(error) => {
                            serde_json::json!({"status":"rejected","name":attempt.name,"error":error})
                        }
                    }
                }
                Err(error) => serde_json::json!({"status":"rejected","error":error.to_string()}),
            };
            writeln!(output, "{answer}").map_err(|e| e.to_string())?;
            output.flush().map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    if cmd=="check-contract-proof" {
        let name=args.get(2).ok_or("missing obligation name")?;
        let file=args.get(3).ok_or("missing proof file")?;
        let v:serde_json::Value=serde_json::from_slice(&read_bounded(file,verified_language::registry::MAX_VIEW_BYTES)?).map_err(|e|e.to_string())?;
        let bundle=v.get("knowledge").filter(|v|!v.is_null()).map(|v|serde_json::from_value(v.clone()).map_err(|e|e.to_string())).transpose()?;
        verified_language::contracts::check_proof(&p,name,v.get("proof").ok_or("missing proof")?.clone(),bundle.as_ref())?;
        println!("checked contract obligation {name}");return Ok(());
    }
    if cmd=="emit-contract-obligations" {
        let output=arg_value(&args,"-o")?.ok_or("emit-contract-obligations requires -o FILE.json")?;
        let mut context=verified_language::contracts::ProofContext::new(&p)?;
        write(&output,&serde_json::to_string_pretty(&context.export_obligations()?).map_err(|e|e.to_string())?)?;
        println!("wrote {output}; obligations are not accepted proofs");return Ok(());
    }
    if cmd=="check-contracts" {
        let module=core::CheckedModule::from_source(p)?;
        println!("{}",serde_json::json!({"status":"checked","semantics":verified_language::contracts::SEMANTICS,"core_sha256":module.identity()?,"specifications":module.program().contracts.specifications.len(),"invariants":module.program().contracts.invariants.len()}));return Ok(());
    }
    if cmd=="extend-core" {
        let module=core::CheckedModule::from_source(p)?;
        let file=args.get(2).ok_or("extend-core requires REQUEST.json")?;
        let request=serde_json::from_slice(&read_bounded(file,verified_language::registry::MAX_VIEW_BYTES)?).map_err(|e|e.to_string())?;
        let selected=verified_language::source_extension::check(&module,&request)?;
        let output=arg_value(&args,"-o")?.ok_or("extend-core requires -o CORE.json")?;
        write(&output,&String::from_utf8(selected.bytes()?).map_err(|e|e.to_string())?)?;
        println!("{}",serde_json::json!({"status":"checked","input":module.identity()?,"core_sha256":selected.identity()?,"scope":"Conservative typed definitions; no source replacement authority"}));return Ok(());
    }

    let input_module = if cmd == "explain" || (input_receipt && decoded_input_identity.is_none()) {
        Some(core::CheckedModule::from_source(p.clone())?)
    } else {
        None
    };
    if matches!(
        cmd,
        "check-plan" | "emit-plan" | "check-properties" | "check-physical-plan" | "emit-maintained-subjects" | "emit-relational-subjects" | "check-relations" | "emit-protocol-ir" | "plan-work"
    ) {
        let module = core::CheckedModule::from_source(p.clone())?;
        if cmd=="emit-protocol-ir" {
            let output=serde_json::to_string(&ink_core::protocol::graph(&module)?).map_err(|e|e.to_string())?;
            if let Some(path)=arg_value(&args,"-o")?{write(&path,&output)?;}else{println!("{output}");}
            return Ok(());
        }
        if cmd=="emit-relational-subjects" {
            let output=serde_json::to_string(&ink_core::maintained_relations::subjects(&module)?).map_err(|e|e.to_string())?;
            if let Some(path)=arg_value(&args,"-o")?{write(&path,&output)?;}else{println!("{output}");}
            return Ok(());
        }
        if cmd=="check-relations" {
            let packet=args.get(2).ok_or("missing relational package")?;
            let package=ink_core::maintained_relations::from_bytes(&read_bounded(packet,ink_core::registry::MAX_VIEW_BYTES)?)?;
            let checked=ink_core::maintained_relations::check(&module,&package)?;
            println!("{}",serde_json::json!({"status":"checked","source":module.identity()?,"joins":checked.package().joins.len(),"projections":checked.package().projections.len()}));return Ok(());
        }
        if cmd=="emit-maintained-subjects" {
            let subjects=verified_language::maintained::subjects(&module)?;
            let output=serde_json::to_string(&subjects).map_err(|e|e.to_string())?;
            if let Some(path)=arg_value(&args,"-o")? {write(&path,&output)?;} else {println!("{output}");}
            return Ok(());
        }
        let packet = args.get(2).ok_or("missing checked planning package")?;
        let bytes = read_bounded(packet, verified_language::registry::MAX_VIEW_BYTES)?;
        if cmd == "check-properties" {
            let package = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
            let checked = verified_language::property::check(&module, &package)?;
            println!(
                "{}",
                serde_json::json!({"status":"checked","source":module.identity()?,"equations":checked.equations()})
            );
            return Ok(());
        }
        if cmd == "check-physical-plan" {
            let package = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
            let representation = arg_value(&args, "--representation")?
                .map(|path| verified_language::representations::load(&module, &path))
                .transpose()?;
            let checked =
                verified_language::physical::check(&module, representation.as_ref(), &package)?;
            println!(
                "{}",
                serde_json::json!({"status":"checked","source":module.identity()?,"physical":checked.plan()})
            );
            return Ok(());
        }
        let package = verified_language::planning::from_bytes(&bytes)?;
        let checked = verified_language::planning::check(&module, &package)?;
        if cmd == "plan-work" {
            // Reference-interpreter work of the plan's checked selected module
            // on one call. Machine independent and deterministic; it measures
            // semantic work only, so representation and physical choices that
            // keep the selected module unchanged report the baseline's work.
            // CALLS.json: [{"function": name, "args": [...]}, ...], at most 512.
            let calls = args.get(3).ok_or("plan-work requires CALLS.json")?;
            let selected = checked.module().program();
            let json: serde_json::Value = serde_json::from_slice(&read_bounded(calls, 64_000_000)?)
                .map_err(|e| e.to_string())?;
            let rows = json.as_array().ok_or("calls must be a JSON array")?;
            if rows.is_empty() || rows.len() > 512 {
                return Err("plan-work takes 1..512 calls".into());
            }
            let mut fuels = vec![];
            let mut values = vec![];
            for row in rows {
                let name = row["function"].as_str().ok_or("call needs a function name")?;
                let vals = row["args"].as_array().ok_or("call needs an argument array")?;
                let f = selected
                    .functions
                    .iter()
                    .find(|f| f.name == name)
                    .ok_or("function not found")?;
                if vals.len() != f.params.len() {
                    return Err("argument count mismatch".into());
                }
                let vs = vals
                    .iter()
                    .zip(&f.params)
                    .map(|(v, (_, t))| eval::Value::from_program_json(v, t, selected))
                    .collect::<LangResult<Vec<_>>>()?;
                let limit = 4_000_000_000u64;
                let mut fuel = limit;
                values.push(eval::call(selected, name, vs, &mut fuel)?.json());
                fuels.push((limit - fuel).to_string());
            }
            println!(
                "{}",
                serde_json::json!({"status":"checked","semantics":"ink-reference-work-v1","input":module.identity()?,
                "selected":checked.module().identity()?,"plan_sha256":verified_language::planning::identity(checked.package())?,
                "fuel":fuels,"values":values,
                "scope":"Reference interpreter fuel of the checked selected module per call; not a target timing"})
            );
            return Ok(());
        }
        let state = planning_state(&checked)?;
        if let Some(out) = arg_value(&args, "--state-out")? {
            write(
                &out,
                &serde_json::to_string(&state).map_err(|e| e.to_string())?,
            )?;
        }
        if cmd == "check-plan" {
            if let Some(target) = arg_value(&args, "--target")? {
                planning_capability(&checked, &target)?;
            }
        }
        if cmd == "emit-plan" {
            let out = arg_value(&args, "-o")?.ok_or("emit-plan requires -o OUTPUT")?;
            let target = arg_value(&args, "--target")?.unwrap_or_else(|| "rust".into());
            verified_language::compiled_plans::emit(&checked, &target, Path::new(&out))?;
        }
        println!(
            "{}",
            serde_json::json!({"status":"checked","input":module.identity()?,"selected":checked.module().identity()?,
            "steps":checked.package().steps.len(),"plan_sha256":verified_language::planning::identity(checked.package())?,"state":state})
        );
        return Ok(());
    }
    if cmd=="build-model" {
        for arg in &args {
            if arg.starts_with("--")&&!["--core","--restore","--target","--cargo","--contract-proofs","--termination-proofs","--freeze","--freeze-roots","--specialize-frozen","--python","--gpu-max-grouped-scalar-float-ops"].contains(&arg.as_str()){return Err(format!("unsupported build-model option {arg}; use --specialize-frozen for checked immutable-state specialization"));}
        }
        let trace=args.get(2).ok_or("build-model requires TRACE.json")?;
        let trace_bytes=read_bounded(trace,16_000_000)?;
        let initial=arg_value(&args,"--restore")?.map(|path|read_bounded(&path,64_000_000)).transpose()?;
        let target=arg_value(&args,"--target")?.unwrap_or_else(||"native".into());
        let out=arg_value(&args,"-o")?.ok_or("build-model requires -o NEW_DIRECTORY")?;
        let module=core::CheckedModule::from_source(p)?;
        let mut frozen=std::collections::BTreeSet::new();
        let all_trainable=args.iter().any(|arg|arg=="--freeze");
        if all_trainable {frozen.extend(module.program().contracts.learning.trainable.iter().cloned());}
        if let Some(names)=arg_value(&args,"--freeze-roots")? {
            for name in names.split(',') {let name=name.trim();if name.is_empty(){return Err("--freeze-roots requires nonempty state names".into());}frozen.insert(name.to_owned());}
        }
        if all_trainable && frozen.is_empty(){return Err("--freeze found no trainable roots; use --freeze-roots for other prepared state".into());}
        let frozen=frozen.into_iter().collect::<Vec<_>>();
        let result=verified_language::training::build_model_specialized_with_limits(&module,&trace_bytes,initial.as_deref(),&target,Path::new(&out),arg_value(&args,"--cargo")?.as_deref(),&frozen,args.iter().any(|arg|arg=="--specialize-frozen"),arg_value(&args,"--python")?.as_deref(),gpu_limits)?;
        println!("{result}");return Ok(());
    }
    if cmd == "build" {
        if let Some(file) = arg_value(&args, "--plan")? {
            for arg in &args {
                if arg.starts_with("--")
                    && ![
                        "--plan",
                        "--js-metadata",
                        "--initial-state",
                        "--core",
                        "--target",
                        "--cargo",
                        "--contract-proofs",
                        "--termination-proofs",
                        "--gpu-max-grouped-scalar-float-ops",
                    ]
                    .contains(&arg.as_str())
                {
                    return Err(format!("unsupported plan build option {arg}"));
                }
            }
            let seed = arg_value(&args,"--initial-state")?;
            let module = core::CheckedModule::from_source(p)?;
            let package = verified_language::planning::from_bytes(&read_bounded(
                &file, verified_language::registry::MAX_VIEW_BYTES)?)?;
            let plan = verified_language::planning::check(&module, &package)?;
            let target = arg_value(&args, "--target")?.unwrap_or_else(|| "native".into());
            let out = arg_value(&args, "-o")?.ok_or("build requires -o OUTPUT")?;
            let Some(seed) = seed else {
                if target != "rust" {
                    return Err("build --plan without --initial-state requires --target rust; use compile --plan for other uninitialized targets".into());
                }
                if arg_value(&args, "--cargo")?.is_some() {
                    return Err("build --plan --target rust emits a project; run Cargo on that project separately".into());
                }
                verified_language::compiled_plans::build_rust_project_with_source_types(
                    &plan, Path::new(&out), &source_types,
                )?;
                println!("wrote complete rust project to {out}");
                return Ok(());
            };
            verified_language::compiled_plans::build_initialized_with_metadata(
                &plan,
                &target,
                Path::new(&out),
                &read_bounded(&seed, 64_000_000)?,
                arg_value(&args, "--cargo")?.as_deref(),
                gpu_limits,
                js_metadata,
            )?;
            return Ok(());
        }
    }
    if cmd == "emit-parameter-loans" {
        let out = arg_value(&args, "-o")?.ok_or("emit-parameter-loans requires -o PLAN.json")?;
        let module = core::CheckedModule::from_source(p)?;
        let input = module.identity()?;
        let sites = verified_language::physical::parameter_read_sites(&module)?;
        let steps = if sites.is_empty() { vec![] } else {
            vec![serde_json::json!({"kind":"physical","package":{
                "schema":1,"semantics":verified_language::physical::SEMANTICS,
                "input_core_sha256":input,"borrow_reads":sites,
            }})]
        };
        let package: verified_language::planning::Package = serde_json::from_value(serde_json::json!({
            "schema":1,"semantics":verified_language::planning::SEMANTICS,
            "input_core_sha256":input,"steps":steps,
        })).map_err(|e| e.to_string())?;
        let bytes = verified_language::planning::canonical(&package)?;
        write(&out, std::str::from_utf8(&bytes).map_err(|e| e.to_string())?)?;
        return Ok(());
    }
    let semantic_selection = prepare_selection(&args, &p)?;
    if let Some(selected) = &semantic_selection {
        p = selected.module().program().clone();
    }
    match cmd {
        "explain" => {
            let input = input_module.as_ref().unwrap();
            let selected = core::CheckedModule::from_source(p.clone())?;
            let subject = verified_language::optimisation::subject(input)?;
            let checkpoint = match &semantic_selection {
                Some(plan) => verified_language::snapshot::selected_layout(plan),
                None => verified_language::snapshot::layout(&p),
            }
            .map(|layout| {
                serde_json::json!({
                    "program":layout.program.iter().map(|b| format!("{b:02x}")).collect::<String>(),
                    "schema":layout.schema.iter().map(|b| format!("{b:02x}")).collect::<String>(),
                    "roots":layout.roots.iter().map(|r| &r.0).collect::<Vec<_>>(),
                    "events":layout.events.iter().map(|e| &e.0).collect::<Vec<_>>()
                })
            });
            println!("{}", serde_json::to_string_pretty(&serde_json::json!({
                "schema":1,"module":p.module,"semantics":selected.semantics(),
                "input_core_sha256":input.identity()?,"selected_core_sha256":selected.identity()?,
                "selection":semantic_selection.as_ref().map(|s| s.evidence()),
                "applications":semantic_selection.as_ref().map(|s| &s.package().applications),
                "whole_action_selection":semantic_selection.as_ref().and_then(|s| s.package().action_replacement.as_ref()).map(|r| serde_json::json!({
                    "semantics":verified_language::action_model::SEMANTICS,
                    "actions":r.proofs.keys().collect::<Vec<_>>(),
                    "scope":"Equal complete projected source transitions; fixed projection, codecs and native emission remain trusted. See the selection artifact for proof terms."
                })),
                "eligible_regions":subject.functions.keys().collect::<Vec<_>>(),"unavailable_regions":subject.unavailable,
                "functions":p.functions.iter().map(|f| serde_json::json!({"name":f.name,"params":f.params,"result":f.result})).collect::<Vec<_>>(),
                "actions":p.actions.iter().map(|a| serde_json::json!({"name":a.name,"kind":a.kind,"params":a.params,"result":a.result,"reads":a.reads,"writes":a.writes,"emits":a.emits})).collect::<Vec<_>>(),
                "checkpoint":match checkpoint {Ok(v)=>v,Err(e)=>serde_json::json!({"unavailable":e})},
                "trust":["Rust checker and source/primitive correspondence","target emission and toolchains","runtime adapters and device drivers"],
                "scope":"Checked source and selection inspection. This command neither executes actions nor proves generated machine code."
            })).map_err(|e| e.to_string())?);
        }
        "check-action-values" | "emit-action-values" => {
            let module = core::CheckedModule::from_source(p)?;
            let actions = verified_language::action_ir::CheckedActions::elaborate_with_frozen_roots(&module)?;
            let file = arg_value(&args, "--syntax-roles")?
                .ok_or("action values require --syntax-roles SYNTAX.json")?;
            let syntax =
                serde_json::from_slice(&read_bounded(&file, 16_384)?).map_err(|e| e.to_string())?;
            let file = arg_value(&args, "--value-roles")?
                .ok_or("action values require --value-roles VALUES.json")?;
            let roles =
                serde_json::from_slice(&read_bounded(&file, 16_384)?).map_err(|e| e.to_string())?;
            let file =
                arg_value(&args, "--view")?.ok_or("action values require --view VIEW.json")?;
            let view = serde_json::from_slice(&read_bounded(
                &file,
                verified_language::registry::MAX_VIEW_BYTES,
            )?)
            .map_err(|e| e.to_string())?;
            let codec = verified_language::action_values::ActionValues::bind(
                &actions, &view, &syntax, &roles,
            )?;
            if cmd == "emit-action-values" {
                let name = args.get(2).ok_or("missing action name")?;
                let file = args.get(3).ok_or("missing ARGS.json")?;
                let raw: serde_json::Value =
                    serde_json::from_slice(&read_bounded(file, 1_048_576)?)
                        .map_err(|e| e.to_string())?;
                let raw = raw.as_array().ok_or("expected argument array")?;
                let action = module
                    .program()
                    .actions
                    .iter()
                    .find(|a| a.name == *name)
                    .ok_or("unknown bound source action")?;
                if raw.len() != action.params.len() {
                    return Err("action argument count mismatch".into());
                }
                let values = action
                    .params
                    .iter()
                    .zip(raw)
                    .map(|((_, ty), v)| {
                        verified_language::stateful::Value::from_json(v, ty, module.program())
                    })
                    .collect::<LangResult<Vec<_>>>()?;
                let terms = codec.encode_arguments(name, &values, Default::default())?;
                let out =
                    arg_value(&args, "-o")?.ok_or("emit-action-values requires -o IMAGE.json")?;
                write(
                    &out,
                    &serde_json::to_string_pretty(&serde_json::json!({
                        "schema":1,"semantics":verified_language::action_values::SEMANTICS,
                        "source":actions.source_identity(),"actions":actions.identity()?,
                        "action":name,"arguments":terms
                    }))
                    .map_err(|e| e.to_string())?,
                )?;
            }
            println!(
                "{}",
                serde_json::json!({"status":"checked",
                "semantics":verified_language::action_values::SEMANTICS,
                "source":actions.source_identity(),"actions":actions.identity()?,
                "trust":"Exact code and typed value data only; codecs remain trusted. No interpreter refinement or replacement authority."})
            );
        }
        "emit-source-syntax" | "check-source-syntax" => {
            let module = core::CheckedModule::from_source(p)?;
            let actions = verified_language::action_ir::CheckedActions::elaborate_with_frozen_roots(&module)?;
            let file =
                arg_value(&args, "--roles")?.ok_or("source syntax requires --roles ROLES.json")?;
            let roles: verified_language::source_syntax::Roles =
                serde_json::from_slice(&read_bounded(&file, 16_384)?).map_err(|e| e.to_string())?;
            if cmd == "emit-source-syntax" {
                let declarations = verified_language::source_syntax::grammar(&roles);
                let program = verified_language::source_syntax::definition(&actions, &roles)?;
                let out = arg_value(&args, "-o")?
                    .ok_or("emit-source-syntax requires -o EXPECTED.json")?;
                write(
                    &out,
                    &serde_json::to_string_pretty(&serde_json::json!({
                        "schema":1,"semantics":verified_language::source_syntax::SEMANTICS,
                        "source":actions.source_identity(),"actions":actions.identity()?,
                        "grammar":declarations,"program":program
                    }))
                    .map_err(|e| e.to_string())?,
                )?;
            } else {
                let file = arg_value(&args, "--view")?
                    .ok_or("check-source-syntax requires --view VIEW.json")?;
                let bundle: verified_language::registry::Bundle = serde_json::from_slice(
                    &read_bounded(&file, verified_language::registry::MAX_VIEW_BYTES)?,
                )
                .map_err(|e| e.to_string())?;
                verified_language::source_syntax::BoundSyntax::bind(&actions, &bundle, &roles)?;
            }
            println!(
                "{}",
                serde_json::json!({"status":"checked",
                "semantics":verified_language::source_syntax::SEMANTICS,
                "source":actions.source_identity(),"actions":actions.identity()?,
                "trust":"Exact complete code-data binding only. Source checking, elaboration and codecs remain trusted; no interpreter refinement or replacement authority."})
            );
        }
        "emit-semantic" => {
            let module = core::CheckedModule::from_source(p)?;
            let out = arg_value(&args, "-o")?.ok_or("emit-semantic requires -o SUBJECT.json")?;
            write(
                &out,
                &serde_json::to_string_pretty(&verified_language::optimisation::subject(&module)?)
                    .map_err(|e| e.to_string())?,
            )?;
        }
        "check-representation"
        | "check-migration"
        | "emit-representation"
        | "execute-representation" => {
            verified_language::representations::run(
                cmd,
                core::CheckedModule::from_source(p)?,
                &args,
            )?;
        }
        "emit-function-model" => {
            let module = core::CheckedModule::from_source(p)?;
            let names = arg_value(&args, "--functions")?
                .ok_or("emit-function-model requires --functions NAME[,NAME...]")?;
            let names = names.split(',').map(str::to_owned).collect();
            let model = verified_language::action_model::FunctionProjection::derive(&module, &names)?;
            let out = arg_value(&args, "-o")?.ok_or("emit-function-model requires -o MODEL.json")?;
            let wire = verified_language::registry::canonical(&model)?;
            write(&out, std::str::from_utf8(&wire).map_err(|e| e.to_string())?)?;
            println!("{}", serde_json::json!({"status":"projected", "semantics":model.semantics,
                "source":model.source,"functions":model.functions.keys().collect::<Vec<_>>(),
                "trust":"Checked source-to-function projection; native lowering and host execution remain trusted."}));
        }
        "emit-action-model" => {
            let module = core::CheckedModule::from_source(p)?;
            let mode = match arg_value(&args, "--projection")?.as_deref() {
                None | Some("legacy") => verified_language::action_model::ProjectionMode::Legacy,
                Some("structural-v2") => verified_language::action_model::ProjectionMode::StructuralV2,
                _ => return Err("unknown action projection mode".into()),
            };
            let model = verified_language::action_model::Projection::derive_mode(&module, mode)?;
            let out = arg_value(&args, "-o")?.ok_or("emit-action-model requires -o MODEL.json")?;
            // Match the checked transport: deeply nested pretty indentation can
            // exceed its byte bound even when the complete canonical model fits.
            let wire = verified_language::registry::canonical(&model)?;
            write(&out, std::str::from_utf8(&wire).map_err(|e| e.to_string())?)?;
            // Derived sortedness predicates, for producers that prove the
            // invariant; the checker recomputes them and grants nothing here.
            if let Some(path) = arg_value(&args, "--sorted-tables")? {
                let wire = verified_language::registry::canonical(&model.sorted_tables()?)?;
                write(&path, std::str::from_utf8(&wire).map_err(|e| e.to_string())?)?;
            }
            println!(
                "{}",
                serde_json::json!({"status":"projected", "semantics":model.semantics,
                "source":module.identity()?, "trust":"Checked source-to-transition projection; native lowering and host execution remain trusted."})
            );
        }
        "emit-actions" | "check-actions" => {
            let module = core::CheckedModule::from_source(p)?;
            let actions = if cmd == "check-actions" {
                let file = args
                    .get(2)
                    .ok_or("check-actions requires SOURCE ACTIONS.json")?;
                let mut bytes = Vec::new();
                fs::File::open(file)
                    .map_err(|e| e.to_string())?
                    .take(core::MAX_BYTES as u64 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|e| e.to_string())?;
                verified_language::action_ir::CheckedActions::from_bytes(&module, &bytes)?
            } else {
                verified_language::action_ir::CheckedActions::elaborate_with_frozen_roots(&module)?
            };
            let action_bytes=actions.bytes()?;
            let action_metadata:serde_json::Value=serde_json::from_slice(&action_bytes).map_err(|e|e.to_string())?;
            if cmd == "emit-actions" {
                let out = arg_value(&args, "-o")?.ok_or("emit-actions requires -o ACTIONS.json")?;
                write(
                    &out,
                    std::str::from_utf8(&action_bytes).map_err(|e| e.to_string())?,
                )?;
            }
            println!(
                "{}",
                serde_json::json!({"status":"checked","semantics":action_metadata["semantics"],"source":actions.source_identity(),"actions_sha256":actions.identity()?,"trust":"Source checking, typed elaboration and execution adapters remain trusted; no action-body refinement proof"})
            );
        }
        "emit-sum-codecs" => {
            let module=core::CheckedModule::from_source(p)?;
            let mut schemas=Vec::new();
            for ty in verified_language::sum_codec::source_types(&module)? {
                if let Ok(schema)=verified_language::sum_codec::schema(&module,&ty) { schemas.push(schema); }
            }
            let out=arg_value(&args,"-o")?.ok_or("emit-sum-codecs requires -o")?;
            write(&out,&serde_json::to_string(&schemas).map_err(|e|e.to_string())?)?;
            println!("{}",serde_json::json!({"status":"codec-semantics","sums":schemas.len()}));
        }
        "check-sum-codec" => {
            let module=core::CheckedModule::from_source(p)?;
            let path=args.get(2).ok_or("check-sum-codec requires LAYOUT.json")?;
            let layout=serde_json::from_slice(&read_bounded(path,verified_language::registry::MAX_VIEW_BYTES)?).map_err(|e|e.to_string())?;
            verified_language::sum_codec::check(&module,&layout)?;
            println!("{}",serde_json::json!({"status":"checked","source":module.identity()?}));
        }
        "emit-record-codec" => {
            let record=arg_value(&args,"--entry")?.ok_or("emit-record-codec requires --entry RECORD")?;
            let module=core::CheckedModule::from_source(p)?;
            let schema=verified_language::record_codec::schema(&module,&record)?;
            let out=arg_value(&args,"-o")?.ok_or("emit-record-codec requires -o")?;
            write(&out,&serde_json::to_string(&schema).map_err(|e|e.to_string())?)?;
            println!("{}",serde_json::json!({"status":"codec-semantics","field":schema.field}));
        }
        "emit-column-codec" => {
            let record=arg_value(&args,"--entry")?.ok_or("emit-column-codec requires --entry RECORD")?;
            let schema=verified_language::column_codec::schema(&p,&record)?;
            let out=arg_value(&args,"-o")?.ok_or("emit-column-codec requires -o")?;
            write(&out,&serde_json::to_string(&schema).map_err(|e|e.to_string())?)?;
            println!("{}",serde_json::json!({"status":"codec-semantics","fields":schema.fields.len()}));
        }
        "emit-bounds-obligations" => {
            let module=core::CheckedModule::from_source(p)?;
            let goals=verified_language::bounds::obligations(&module)?;
            let out=arg_value(&args,"-o")?.ok_or("emit-bounds-obligations requires -o")?;
            write(&out,&serde_json::to_string(&serde_json::json!({"schema":1,"semantics":verified_language::bounds::SEMANTICS,"source":module.identity()?,"map_obligations":verified_language::bounds::map_obligations(&module)?,"obligations":goals})).map_err(|e|e.to_string())?)?;
            println!("{}",serde_json::json!({"status":"source-bound","sites":goals.len()}));
        }
        "emit-access" | "check-access" => {
            let module = core::CheckedModule::from_source(p)?;
            let actions = verified_language::action_ir::CheckedActions::elaborate_with_frozen_roots(&module)?;
            let access = if cmd == "check-access" {
                let file = args
                    .get(2)
                    .ok_or("check-access requires SOURCE ACCESS.json")?;
                let mut bytes = Vec::new();
                fs::File::open(file)
                    .map_err(|e| e.to_string())?
                    .take(core::MAX_BYTES as u64 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|e| e.to_string())?;
                verified_language::access::CheckedAccess::from_bytes(&actions, &bytes)?
            } else {
                verified_language::access::CheckedAccess::derive(&actions)?
            };
            if cmd == "emit-access" {
                let out = arg_value(&args, "-o")?.ok_or("emit-access requires -o ACCESS.json")?;
                write(
                    &out,
                    &String::from_utf8(access.bytes()?).map_err(|e| e.to_string())?,
                )?;
            }
            println!("{}", serde_json::json!({"status":"checked",
                "semantics":verified_language::access::SEMANTICS,
                "source":access.source_identity(), "actions_sha256":access.actions_identity(),
                "trust":"Conservative source-bound point accesses. No cache-retention, replacement or scheduling authority."}));
        }
        "emit-effects" | "check-effects" => {
            let module = core::CheckedModule::from_source(p)?;
            let actions = verified_language::action_ir::CheckedActions::elaborate_with_frozen_roots(&module)?;
            let effects = if cmd == "check-effects" {
                let file = args
                    .get(2)
                    .ok_or("check-effects requires SOURCE EFFECTS.json")?;
                let mut bytes = Vec::new();
                fs::File::open(file)
                    .map_err(|e| e.to_string())?
                    .take(core::MAX_BYTES as u64 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|e| e.to_string())?;
                verified_language::effects::CheckedEffects::from_bytes(&actions, &bytes)?
            } else {
                verified_language::effects::CheckedEffects::derive(&actions)?
            };
            if cmd == "emit-effects" {
                let out = arg_value(&args, "-o")?.ok_or("emit-effects requires -o EFFECTS.json")?;
                write(
                    &out,
                    &String::from_utf8(effects.bytes()?).map_err(|e| e.to_string())?,
                )?;
            }
            println!(
                "{}",
                serde_json::json!({"status":"checked", "semantics":verified_language::effects::SEMANTICS,
                "source":effects.source_identity(), "actions_sha256":effects.actions_identity(), "effects_sha256":effects.identity()?,
                "trust":"Conservative source-body effects from trusted checking. Not a whole-action refinement proof or replacement authority"})
            );
        }
        "emit-data-image-sites" => {
            let module = core::CheckedModule::from_source(p)?;
            let subjects = verified_language::data_images::subjects(&module)?;
            let value = serde_json::json!({"schema":1,"source":module.identity()?,"sites":subjects});
            let bytes = serde_json::to_string(&value).map_err(|e|e.to_string())?;
            if let Some(out) = arg_value(&args,"-o")? { write(&out,&bytes)?; }
            else { println!("{bytes}"); }
        }
        "emit-core" | "check-core" => {
            let module = core::CheckedModule::from_source(p)?;
            if cmd == "emit-core" {
                let out = arg_value(&args, "-o")?.ok_or("emit-core requires -o CORE.json")?;
                let bytes = module.bytes()?;
                write(&out, std::str::from_utf8(&bytes).map_err(|e| e.to_string())?)?;
                if let (Some(capture), Some(files)) = (&capture_path, &captured_files) {
                    use sha2::{Digest, Sha256};
                    let captured = serde_json::json!({"schema":1,
                        "semantics":"ink-source-capture-v1",
                        "core_sha256":format!("{:x}", Sha256::digest(&bytes)),
                        "files":files.iter().map(|f| serde_json::json!({
                            "path":f.path,"module":f.module,"sha256":f.sha256,"source":f.source
                        })).collect::<Vec<_>>(),
                        "scope":"Exact source bytes consumed by this load, not a filesystem-wide atomic snapshot or proof authority."});
                    write(capture, &serde_json::to_string_pretty(&captured).map_err(|e|e.to_string())?)?;
                }
            }
            println!(
                "{}",
                serde_json::json!({"status":"checked", "semantics":module.semantics(),
                "core_sha256":module.identity()?, "functions":module.program().functions.len(),
                "actions":module.program().actions.len(), "trust":"Rust structural/type/effect checks; no proof of checker or backend correctness"})
            );
        }
        "build-render" => {
            if args.iter().any(|argument| argument.starts_with("--") &&
                !["--shader", "--graphics", "--core", "--termination-proofs", "--contract-proofs", "--source-map"].contains(&argument.as_str()))
            {
                return Err("unsupported build-render option".into());
            }
            let function = args.get(2).ok_or("build-render requires a frame function")?;
            let mut graphics_identity = None;
            let shader = match (arg_value(&args, "--shader")?, arg_value(&args, "--graphics")?) {
                (Some(_), Some(_)) => return Err("select either --graphics or --shader".into()),
                (Some(_), None) if source_map => return Err("--source-map requires Ink graphics source".into()),
                (Some(file), None) => String::from_utf8(read_bounded(
                    &file, verified_language::graphics::MAX_EXTERNAL_WGSL_BYTES,
                )?).map_err(|error| error.to_string())?,
                (None, Some(file)) => {
                    let imported = verified_language::modules::load(&file)?;
                    let checks = core::CheckedModule::from_source(imported.program)?;
                    if source_map {
                        captured_files = Some(imported.files);
                        graphics_identity = Some(checks.identity()?);
                    }
                    imported.graphics.ok_or("source has no graphics declarations")?.wgsl
                }
                (None, None) => render_graphics.ok_or("build-render requires graphics declarations, --graphics SOURCE or --shader FILE")?.wgsl,
            };
            let output = arg_value(&args, "-o")?.ok_or("build-render requires -o DIRECTORY")?;
            let module = core::CheckedModule::from_source(p)?;
            verified_language::render::build(&module, function, &shader, Path::new(&output))?;
            if source_map {
                verified_language::development::maps::render_shader(
                    captured_files.as_deref().ok_or("missing Ink graphics source")?,
                    graphics_identity.unwrap_or(module.identity()?), &Path::new(&output).join("shader.wgsl"))?;
            }
            println!("wrote portable render frame to {output}");
        }
        "emit-state" => {
            let out = arg_value(&args, "-o")?.ok_or("emit-state requires -o DIRECTORY")?;
            let wasm_abi = args.iter().any(|s| s == "--wasm-abi");
            let owned_module;
            let module = if let Some(selected) = semantic_selection.as_ref() {
                selected.module()
            } else {
                owned_module = core::CheckedModule::from_source(p.clone())?;
                &owned_module
            };
            let storage = state_table_storage(&args)?;
            let mut project = emit_state_project_source(module, semantic_selection.as_ref(), storage)?;
            verified_language::runtime::emit_rust_contracts(&project, Path::new(&out))?;
            let code = &mut project.source;
            code.push_str(&source_types.rust_exports(module.program()));
            if wasm_abi {
                code.push_str(state_native::WASM_ABI);
            }
            code.push_str(verified_language::runtime::NATIVE_STATE_ADAPTER);
            code.push_str(verified_language::runtime::INITIAL_STATE_INCLUDE);
            verified_language::runtime::emit_native_state_host(Path::new(&out))?;
            verified_language::runtime::emit_initial_state(Path::new(&out),None)?;
            write(&format!("{out}/src/lib.rs"), code)?;
            write(
                &format!("{out}/src/main.rs"),
                verified_language::runtime::COMPLETE_STATE_RUNNER,
            )?;
            write(&format!("{out}/Cargo.toml"), "[package]\nname = \"compiled-state\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[lib]\ncrate-type = [\"rlib\", \"cdylib\"]\n[dependencies]\nnum-bigint = \"=0.4.8\"\nsha2 = \"=0.10.9\"\nserde_json = {version=\"=1.0.151\",features=[\"float_roundtrip\"]}\n[profile.release]\nlto = \"thin\"\ncodegen-units = 1\n")?;
            let plan = serde_json::json!({"schema":1,"core_sha256":module.identity()?,"semantic_selection":semantic_selection.as_ref().map(|s|s.evidence()),"trust":["source checking","literal typed Rust lowering","primitive support","Rust/LLVM"]});
            write(
                &format!("{out}/plan.json"),
                &serde_json::to_string_pretty(&plan).map_err(|e| e.to_string())?,
            )?;
            println!("wrote native state project to {out}");
        }
        "execute" => {
            let script_path = args.get(2).ok_or("execute requires SCRIPT.json")?;
            let script: serde_json::Value =
                serde_json::from_slice(&fs::read(script_path).map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())?;
            let mut runtime = if let Some(snapshot) = arg_value(&args, "--restore")? {
                let bytes = fs::read(snapshot).map_err(|e| e.to_string())?;
                if let Some(selected) = &semantic_selection {
                    if bytes.starts_with(b"VLSTATE\0") {
                        stateful::Runtime::restore_portable_selected(selected, &bytes)?
                    } else {
                        stateful::Runtime::restore_selected(selected, &bytes)?
                    }
                } else if bytes.starts_with(b"VLSTATE\0") {
                    stateful::Runtime::restore_portable(p.clone(), &bytes)?
                } else {
                    stateful::Runtime::restore(p.clone(), &bytes)?
                }
            } else if let Some(selected) = &semantic_selection {
                stateful::Runtime::new_selected(selected)?
            } else {
                stateful::Runtime::new(p.clone())?
            };

            let mut output = Vec::new();
            for step in script
                .as_array()
                .ok_or("script must be an array of calls")?
            {
                let name = step
                    .get("call")
                    .and_then(|v| v.as_str())
                    .ok_or("each script step needs call")?;
                let arguments = step.get("args").ok_or("each script step needs args")?;
                output.push(runtime.invoke_json(name, arguments)?.json());
            }
            if let Some(file) = arg_value(&args, "--snapshot-out")? {
                let bytes = if args.iter().any(|s| s == "--portable") {
                    runtime.checkpoint_portable()?
                } else {
                    runtime.checkpoint()?
                };
                if let Some(dir) = Path::new(&file).parent() {
                    if !dir.as_os_str().is_empty() {
                        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
                    }
                }
                fs::write(file, bytes).map_err(|e| e.to_string())?;
            }
            println!(
                "{}",
                serde_json::to_string_pretty(&output).map_err(|e| e.to_string())?
            );
        }
        "emit-mir" => {
            let module = core::CheckedModule::from_source(p.clone())?;
            let mut mir = ink_core::mir::lower(&module);
            if args.iter().any(|a| a == "--simplify") {
                ink_core::mir::simplify(&mut mir);
            }
            ink_core::mir::verify(&mir)?;
            let text = serde_json::to_string_pretty(&mir).map_err(|e| e.to_string())?;
            match arg_value(&args, "-o")? {
                Some(out) => {
                    write(&out, &text)?;
                    let summary: Vec<serde_json::Value> = mir.graphs.iter().map(|g| serde_json::json!({"name": g.name, "kind": g.kind, "placement": g.placement, "schedule": g.schedule})).collect();
                    println!("{}", serde_json::json!({"graphs": summary, "unsupported": mir.unsupported}));
                }
                None => println!("{text}"),
            }
        }
        "emit-circuit" => {
            let function = args.get(2).ok_or("emit-circuit requires FUNCTION")?;
            let module = core::CheckedModule::from_source(p.clone())?;
            let learned = if p.contracts.learning.holes.is_empty() {
                None
            } else {
                let mut runtime = match arg_value(&args, "--restore")? {
                    Some(path) => stateful::Runtime::restore_portable(p.clone(), &read_bounded(&path, 64_000_000)?)?,
                    None => stateful::Runtime::from_checked(&module)?,
                };
                Some(runtime.invoke_json(ink_core::holes::GET, &serde_json::json!([]))?.result.json())
            };
            let circuit = verified_language::circuit::lower(&module, function, learned.as_ref())?;
            let out = arg_value(&args, "-o")?.ok_or("emit-circuit requires -o CIRCUIT.json")?;
            write(&out, &serde_json::to_string(&circuit).map_err(|e| e.to_string())?)?;
            let terms: usize = circuit.nodes.iter().map(|n| match n { verified_language::circuit::Node::Affine { terms, .. } => terms.len(), _ => 0 }).sum();
            println!("{}", serde_json::json!({"function": function, "nodes": circuit.nodes.len(), "weights": terms, "inputs_checked": circuit.params.iter().map(|x| x.values.len()).product::<usize>(), "holes": circuit.holes}));
        }
        "train-circuit" => {
            let function = args.get(2).ok_or("train-circuit requires FUNCTION")?;
            let module = core::CheckedModule::from_source(p.clone())?;
            let mut runtime = match arg_value(&args, "--restore")? {
                Some(path) => stateful::Runtime::restore_portable(p.clone(), &read_bounded(&path, 64_000_000)?)?,
                None => stateful::Runtime::from_checked(&module)?,
            };
            let learned = runtime.invoke_json(ink_core::holes::GET, &serde_json::json!([]))?.result.json();
            let circuit = verified_language::circuit::lower(&module, function, Some(&learned))?;
            let data_path = arg_value(&args, "--data")?.ok_or("train-circuit requires --data EXAMPLES.json")?;
            let data: serde_json::Value = serde_json::from_slice(&read_bounded(&data_path, 64_000_000)?).map_err(|e| format!("examples: {e}"))?;
            let mut examples = vec![];
            for e in data.as_array().ok_or("examples must be a list of {args, want}")? {
                let names = e["args"].as_array().ok_or("each example needs args")?;
                let input = names.iter().zip(&circuit.params).map(|(v, p)| {
                    let n = verified_language::circuit::value_name(v)?;
                    p.values.iter().position(|x| x == &n).ok_or_else(|| format!("{n} is not a value of {}", p.name))
                }).collect::<LangResult<Vec<_>>>()?;
                let want = verified_language::circuit::value_name(&e["want"])?;
                let want = circuit.result.iter().position(|x| x == &want).ok_or_else(|| format!("{want} is not a result value"))?;
                examples.push((input, want));
            }
            let number = |flag: &str, default: u64| -> LangResult<u64> {
                arg_value(&args, flag)?.map(|v| v.parse::<u64>().map_err(|_| format!("invalid {flag}"))).transpose().map(|v| v.unwrap_or(default))
            };
            let options = verified_language::circuit::FitOptions { epochs: number("--epochs", 400)? as u32, seed: number("--seed", 0)? };
            let fitted = verified_language::circuit::fit(&circuit, &examples, &options)?;
            let holes = &p.contracts.learning.holes;
            let mut rows = vec![];
            for h in holes {
                if let Some(table) = fitted.tables.get(&h.name) {
                    let before = learned[&h.field].as_array().ok_or("missing hole parameters")?;
                    let listed = verified_language::learn_rows::rows(std::slice::from_ref(h), &serde_json::json!({ h.field.clone(): table }))?;
                    for (e, row) in listed.into_iter().enumerate() {
                        if before.get(e).and_then(|v| v.as_u64()) != Some(table[e] as u64) {
                            rows.push(row);
                        }
                    }
                }
            }
            let edit = verified_language::learn_rows::Edit {
                format: verified_language::learn_rows::EDIT_FORMAT.into(),
                author: Some("circuit-gradient".into()),
                reason: Some(format!("{function}: {} of {} examples correct after fitting, {} before", fitted.correct_after, examples.len(), fitted.correct_before)),
                rows,
            };
            let out = arg_value(&args, "-o")?.ok_or("train-circuit requires -o EDIT.json")?;
            write(&out, &serde_json::to_string_pretty(&edit).map_err(|e| e.to_string())?)?;
            println!("{}", serde_json::json!({"function": function, "examples": examples.len(), "correct_before": fitted.correct_before, "correct_after": fitted.correct_after, "loss_before": fitted.loss_before, "loss_after": fitted.loss_after, "epochs": fitted.epochs, "rows": edit.rows.len()}));
        }
        "emit-holes" => {
            let l = &p.contracts.learning;
            let text = serde_json::to_string_pretty(&serde_json::json!({"format": "ink-holes-v1", "module": p.module, "holes": l.holes, "objectives": l.objectives})).map_err(|e| e.to_string())?;
            match arg_value(&args, "-o")? {
                Some(out) => write(&out, &text)?,
                None => println!("{text}"),
            }
        }
        "learn-rows" => {
            let mut runtime = match arg_value(&args, "--restore")? {
                Some(path) => stateful::Runtime::restore_portable(p.clone(), &read_bounded(&path, 64_000_000)?)?,
                None => stateful::Runtime::new(p.clone())?,
            };
            let params = runtime.invoke_json(ink_core::holes::GET, &serde_json::json!([]))?.result.json();
            let rows = verified_language::learn_rows::rows(&p.contracts.learning.holes, &params)?;
            println!("{}", serde_json::to_string_pretty(&serde_json::json!({"format": verified_language::learn_rows::ROWS_FORMAT, "rows": rows})).map_err(|e| e.to_string())?);
        }
        "gate-edit" => {
            if semantic_selection.is_some() { return Err("gate edits against the source module".into()); }
            let edit_path = args.get(2).ok_or("gate-edit requires EDIT.json")?;
            let edit: verified_language::learn_rows::Edit = serde_json::from_slice(&read_bounded(edit_path, 16_000_000)?)
                .map_err(|e| format!("edit: {e}"))?;
            let objective = arg_value(&args, "--objective")?.ok_or("gate-edit requires --objective NAME")?;
            let data_path = arg_value(&args, "--data")?.ok_or("gate-edit requires --data DATA.json")?;
            let data: serde_json::Value = serde_json::from_slice(&read_bounded(&data_path, 64_000_000)?)
                .map_err(|e| format!("gate data: {e}"))?;
            let out = arg_value(&args, "-o")?.ok_or("gate-edit requires -o MODEL.snapshot")?;
            let initial = arg_value(&args, "--restore")?.map(|path| read_bounded(&path, 64_000_000)).transpose()?;
            let module = core::CheckedModule::from_source(p.clone())?;
            let gated = verified_language::learn_rows::gate(&module, initial.as_deref(), &edit, &objective, &data, args.iter().any(|a| a == "--allow-equal"))?;
            let receipt = serde_json::to_string_pretty(&gated.receipt).map_err(|e| e.to_string())?;
            println!("{receipt}");
            if !gated.admitted {
                return Err(format!("edit rejected: {}", gated.receipt["rejection"].as_str().unwrap_or("not admitted")));
            }
            if let Some(parent) = Path::new(&out).parent() {
                if !parent.as_os_str().is_empty() { fs::create_dir_all(parent).map_err(|e| e.to_string())?; }
            }
            fs::write(&out, gated.snapshot.unwrap_or_default()).map_err(|e| e.to_string())?;
            write(&format!("{out}.receipt.json"), &receipt)?;
            write(&format!("{out}.trace.json"), &serde_json::to_string_pretty(&gated.trace).map_err(|e| e.to_string())?)?;
        }
        "emit-tasks" => {
            let manifest = &p.contracts.tasks;
            let text = serde_json::to_string_pretty(&serde_json::json!({"format": "ink-tasks-v1", "module": p.module, "effects": manifest.effects, "tasks": manifest.tasks})).map_err(|e| e.to_string())?;
            match arg_value(&args, "-o")? {
                Some(out) => write(&out, &text)?,
                None => println!("{text}"),
            }
        }
        "replay-task" => {
            if semantic_selection.is_some() { return Err("replay tasks against the source module".into()); }
            let trace_path = args.get(2).ok_or("replay-task requires TRACE.json")?;
            let trace: verified_language::tasks::Trace = serde_json::from_slice(&read_bounded(trace_path, 64_000_000)?)
                .map_err(|e| format!("task trace: {e}"))?;
            let mut runtime = match arg_value(&args, "--restore")? {
                Some(path) => {
                    let bytes = read_bounded(&path, 64_000_000)?;
                    if bytes.starts_with(b"VLSTATE\0") { stateful::Runtime::restore_portable(p.clone(), &bytes)? } else { stateful::Runtime::restore(p.clone(), &bytes)? }
                }
                None => stateful::Runtime::new(p.clone())?,
            };
            let checked = verified_language::tasks::replay(&mut runtime, &p.contracts.tasks, &trace)?;
            if let Some(file) = arg_value(&args, "--snapshot-out")? {
                let bytes = if args.iter().any(|s| s == "--portable") { runtime.checkpoint_portable()? } else { runtime.checkpoint()? };
                fs::write(file, bytes).map_err(|e| e.to_string())?;
            }
            println!("{}", serde_json::to_string_pretty(&checked).map_err(|e| e.to_string())?);
        }
        "train" if args.iter().any(|a| a == "--objective") => {
            if semantic_selection.is_some() { return Err("train the source module before selecting implementations".into()); }
            let objective = arg_value(&args, "--objective")?.ok_or("missing objective name")?;
            let data_path = arg_value(&args, "--data")?.ok_or("train --objective requires --data DATA.json")?;
            let data: serde_json::Value = serde_json::from_slice(&read_bounded(&data_path, 64_000_000)?)
                .map_err(|e| format!("training data: {e}"))?;
            let number = |flag: &str, default: u64| -> LangResult<u64> {
                arg_value(&args, flag)?.map(|v| v.parse::<u64>().map_err(|_| format!("invalid {flag}"))).transpose().map(|v| v.unwrap_or(default))
            };
            let holes = arg_value(&args, "--holes")?.map(|v| v.split(',').map(str::to_string).collect());
            let method = match arg_value(&args, "--method")?.as_deref() {
                None | Some("coordinate") => verified_language::hole_training::Method::Coordinate,
                Some("relaxed") => verified_language::hole_training::Method::Relaxed,
                Some(other) => return Err(format!("unknown training method {other}; use coordinate or relaxed")),
            };
            let options = verified_language::hole_training::Options { objective, data, budget: number("--budget", 20_000)?, seed: number("--seed", 0)?, holes, method };
            let module = core::CheckedModule::from_source(p.clone())?;
            let initial = arg_value(&args, "--restore")?.map(|path|read_bounded(&path,64_000_000)).transpose()?;
            let trained = verified_language::hole_training::train(&module, initial.as_deref(), &options)?;
            let out = arg_value(&args, "-o")?.ok_or("train requires -o MODEL.snapshot")?;
            if let Some(parent) = Path::new(&out).parent() {
                if !parent.as_os_str().is_empty() { fs::create_dir_all(parent).map_err(|e| e.to_string())?; }
            }
            let receipt = serde_json::to_string_pretty(&trained.receipt).map_err(|e| e.to_string())?;
            fs::write(&out, trained.snapshot).map_err(|e| e.to_string())?;
            write(&format!("{out}.receipt.json"), &receipt)?;
            write(&format!("{out}.trace.json"), &serde_json::to_string_pretty(&trained.trace).map_err(|e| e.to_string())?)?;
            println!("{receipt}");
        }
        "train" => {
            if semantic_selection.is_some() { return Err("train the source module before selecting implementations".into()); }
            let trace_path = args.get(2).ok_or("train requires TRACE.json")?;
            let trace: verified_language::training::Trace = serde_json::from_slice(&read_bounded(trace_path, 16_000_000)?)
                .map_err(|e| e.to_string())?;
            let module = core::CheckedModule::from_source(p.clone())?;
            let initial = arg_value(&args, "--restore")?.map(|path|read_bounded(&path,64_000_000)).transpose()?;
            let trained = verified_language::training::replay_from(&module, &trace, initial.as_deref())?;
            let out = arg_value(&args, "-o")?.ok_or("train requires -o MODEL.snapshot")?;
            let receipt = serde_json::to_string_pretty(&trained.receipt).map_err(|e| e.to_string())?;
            if let Some(parent) = Path::new(&out).parent() {
                if !parent.as_os_str().is_empty() { fs::create_dir_all(parent).map_err(|e| e.to_string())?; }
            }
            fs::write(&out, trained.snapshot).map_err(|e| e.to_string())?;
            write(&format!("{out}.receipt.json"), &receipt)?;
            println!("{receipt}");
        }
        "check" => {
            if !plain_check {
                core::CheckedModule::from_source(p.clone())?;
            }
            println!(
                "checked {} functions; {} states, {} derived values, {} changes/queries",
                p.functions.len(),
                p.states.len(),
                p.keeps.len(),
                p.actions.len()
            );
        }
        "run" => {
            let name = args.get(2).ok_or("missing function name")?;
            let values = args.get(3).ok_or("missing arguments JSON file")?;
            let json: serde_json::Value =
                serde_json::from_slice(&fs::read(values).map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())?;
            let vals = json.as_array().ok_or("arguments must be a JSON array")?;
            let f = p
                .functions
                .iter()
                .find(|f| &f.name == name)
                .ok_or("function not found")?;
            if vals.len() != f.params.len() {
                return Err("argument count mismatch".into());
            }
            let vs = vals
                .iter()
                .zip(&f.params)
                .map(|(v, (_, t))| eval::Value::from_program_json(v, t, &p))
                .collect::<LangResult<Vec<_>>>()?;
            let mut budget = arg_value(&args, "--evaluation-budget")?
                .map(|s| s.parse::<u64>().map_err(|_| "invalid evaluation budget".to_string()))
                .transpose()?.unwrap_or(100_000_000);
            if !(1..=10_000_000_000).contains(&budget) {
                return Err("evaluation budget must be between 1 and 10000000000".into());
            }
            let receipt = if input_receipt {
                use sha2::{Digest, Sha256};
                let original = match &decoded_input_identity {
                    Some(identity) => identity.clone(),
                    None => input_module.as_ref().unwrap().identity()?,
                };
                let selected = match &semantic_selection {
                    Some(selection) => selection.module().identity()?,
                    None => original.clone(),
                };
                // Hash the values accepted by the actual reference decoder.
                // JSON spelling is not value identity (notably for F32).
                let input = serde_json::json!({"schema":1,"semantics":"ink-reference-call-input-v1",
                    "source":selected,"function":name,"arguments":vs.iter().map(eval::Value::json).collect::<Vec<_>>()});
                let bytes = serde_json::to_vec(&input).map_err(|e|e.to_string())?;
                Some((original, selected, format!("{:x}",Sha256::digest(bytes))))
            } else { None };
            let value = eval::call(&p, name, vs, &mut budget)?.json();
            if let Some((original, selected, fingerprint)) = receipt {
                println!("{}",serde_json::json!({"schema":1,"semantics":"ink-reference-call-v1",
                    "input_core_sha256":original,"selected_core_sha256":selected,"function":name,
                    "input_sha256":fingerprint,"value":value}));
            } else {
                println!("{value}");
            }
        }
        "build" | "emit-rust" => {
            let input_core = core::CheckedModule::from_source(p.clone())?;

            let input_identity = input_core.identity()?;
            let input_core_sha256 = semantic_selection
                .as_ref()
                .map(|s| s.evidence().input_core_sha256.clone())
                .unwrap_or(input_identity.clone());
            let replacement = arg_value(&args, "--replacement")?
                .map(|path| {
                    verified_language::implementation::apply_replacement(&mut p, Path::new(&path))
                })
                .transpose()?;
            let implementation = arg_value(&args, "--implementation")?
                .map(|path| verified_language::implementation::apply(&mut p, Path::new(&path)))
                .transpose()?;
            let used: Vec<String> = semantic_selection
                .as_ref()
                .map(|s| s.evidence().applied_laws.clone())
                .unwrap_or_default();
            // Admission checks the whole program. Without a separate
            // replacement or implementation the program is still the one
            // admitted above, so that module and its identity are reused.
            let rechecked;
            let (checked, selected_core_sha256) = if replacement.is_none() && implementation.is_none() {
                (&input_core, input_identity)
            } else {
                check::check(&p)?;
                rechecked = core::CheckedModule::from_source(p.clone())?;
                let identity = rechecked.identity()?;
                (&rechecked, identity)
            };
            if let Some(selected) = &semantic_selection {
                if selected_core_sha256 != selected.module().identity()? {
                    return Err("checked selection provenance cannot be reused after a separate implementation or replacement changes the program".into());
                }
            }
            let maps=if source_map {
                Some(verified_language::development::maps::Maps::for_build(
                    captured_files.as_deref().ok_or("source mapping requires source files")?,checked,
                    input_core_sha256 == selected_core_sha256)?)
            }else{None};
            let out = arg_value(&args, "-o")?.ok_or("build requires -o OUTPUT.o")?;
            let target = arg_value(&args, "--target")?.unwrap_or_else(|| "native".into());
            let initial=arg_value(&args,"--initial-state")?.map(|path|read_bounded(&path,64_000_000)).transpose()?;
            if let Some(bytes)=&initial {
                if replacement.is_some()||implementation.is_some(){return Err("initial state with separate implementation/replacement changes is unsupported".into());}
                if let Some(selected)=&semantic_selection {stateful::Runtime::restore_portable_selected(selected,bytes)?;}
                else {stateful::Runtime::restore_portable_checked(&input_core,bytes)?;}
            }
            let initial_metadata=initial.as_ref().map(|bytes|{
                use sha2::{Digest,Sha256};
                serde_json::json!({"schema":1,"mode":"adaptive","source_core_sha256":input_core_sha256,"snapshot_sha256":format!("{:x}",Sha256::digest(bytes)),"bytes":bytes.len(),"factory":match target.as_str(){"javascript"=>"await createState()","wasm32"=>"entry.mjs createState()","webgpu"|"gpu"=>"loadInk createState() / await createJavaScriptState()",_=>"initial_state() / generated executable"},"scope":"Complete initial logical state; runtime learning and explicit restore remain available. Not frozen specialization."})
            });
            if cmd == "build"
                && !matches!(target.as_str(), "rust" | "native" | "wasm32")
                && arg_value(&args, "--table-storage")?.is_some()
            {
                return Err("--table-storage requires the Rust lowering".into());
            }
            if arg_value(&args, "--route-proof")?.is_some()
                && arg_value(&args, "--route")?.is_none()
            {
                return Err("--route-proof requires --route".into());
            }
            if arg_value(&args, "--route")?.is_some()
                && (cmd != "build" || !matches!(target.as_str(), "webgpu" | "gpu"))
            {
                return Err("explicit routes require the GPU bundle target".into());
            }

            if cmd == "emit-rust" {
                let mut code = emit_state_rust(checked, semantic_selection.as_ref(), &args)?;
                code.push_str(&source_types.rust_exports(checked.program()));
                write(&out, &code)?;
                return Ok(());
            }
            if cmd == "build" && target == "rust" {
                if arg_value(&args, "--route")?.is_some() {
                    return Err("explicit routes require the GPU bundle target".into());
                }
                let mut project = emit_state_project_source(checked, semantic_selection.as_ref(), state_table_storage(&args)?)?;
                project.source.push_str(&source_types.rust_exports(checked.program()));
                verified_language::runtime::emit_rust_project(&project, Path::new(&out))?;
                verified_language::runtime::emit_initial_state(Path::new(&out),initial.as_deref())?;
                write(&format!("{out}/plan.json"),&serde_json::to_string_pretty(&serde_json::json!({"target":target,"table_storage":if target=="rust"{Some(arg_value(&args,"--table-storage")?.unwrap_or_else(||"ordered".into()))}else{None},"initial_state":initial_metadata,"input_core_sha256":input_core_sha256,"selected_core_sha256":selected_core_sha256,"semantic_selection":semantic_selection.as_ref().map(|s|s.evidence()),"semantic_package":semantic_selection.as_ref().map(|s|s.package()),"checked_replacement":replacement,"checked_implementation":implementation,"applied_rule_ids":used,"trust":"literal emission and target runtimes/toolchains remain trusted"})).map_err(|e|e.to_string())?)?;
                if let Some(maps)=&maps { maps.rust(Path::new(&out))?; }
                println!("wrote complete {target} project to {out}");
                return Ok(());
            }
            if cmd == "build" && matches!(target.as_str(), "native" | "wasm32") {
                if arg_value(&args, "--route")?.is_some() {
                    return Err("explicit routes require the GPU bundle target".into());
                }
                let project = std::path::PathBuf::from(format!("{out}.project"));
                let lowering = arg_value(&args,"--lowering")?.unwrap_or_else(||"rust".into());
                if lowering!="rust"{return Err("--lowering must be rust; the C backend has been removed".into());}
                let mut source = emit_state_project_source(checked, semantic_selection.as_ref(), state_table_storage(&args)?)?;
                if source_map {
                    source.source=verified_language::development::maps::Maps::keep_symbols(&source.source);
                }
                verified_language::runtime::emit_rust_project(&source, &project)?;
                verified_language::runtime::emit_initial_state(&project,initial.as_deref())?;
                let cargo = arg_value(&args, "--cargo")?
                    .or_else(|| std::env::var("INK_CARGO").ok())
                    .unwrap_or_else(|| "cargo".into());
                verified_language::runtime::toolchain::complete_program_for(&project,target == "wasm32",Path::new(&out),&cargo,arg_value(&args,"--cpu")?.as_deref())?;
                if target=="wasm32" {if let Some(seed)=&initial {verified_language::initial_state::wasm(Path::new(&out),seed)?;}}
                write(&format!("{out}.plan.json"),&serde_json::to_string_pretty(&serde_json::json!({"target":target,"abi":verified_language::abi::VALUE_ABI,"artifact_kind":if target=="native"{"executable"}else{"wasm_module"},"lowering":lowering,"table_storage":if lowering=="rust"{Some(arg_value(&args,"--table-storage")?.unwrap_or_else(||"ordered".into()))}else{None},"initial_state":initial_metadata,"input_core_sha256":input_core_sha256,"selected_core_sha256":selected_core_sha256,"semantic_selection":semantic_selection.as_ref().map(|s|s.evidence()),"semantic_package":semantic_selection.as_ref().map(|s|s.package()),"checked_replacement":replacement,"checked_implementation":implementation,"applied_rule_ids":used,"trust":if lowering=="rust"{"literal typed Rust emission; Rust toolchain remains trusted"}else{"literal C emission and shared Rust primitive runtime; toolchains remain trusted"}})).map_err(|e|e.to_string())?)?;
                if let Some(maps)=&maps {
                    maps.rust(&project)?;
                    if target=="wasm32" { maps.wasm(Path::new(&out))?; }
                }
                if target=="wasm32" && initial.is_some(){println!("wrote initialized Wasm factory {out}.entry.mjs and component {out}");}else{println!("wrote complete program to {out}");}
                return Ok(());
            }
            let route = arg_value(&args, "--route")?
                .map(|file| {
                    let package = serde_json::from_slice::<
                        verified_language::source_routing::Package,
                    >(&read_bounded(&file, 16_000_000)?)
                    .map_err(|e| e.to_string())?;
                    let module = core::CheckedModule::from_source(p.clone())?;
                    if let Some(file) = arg_value(&args, "--route-proof")? {
                        let evidence = serde_json::from_slice::<
                            verified_language::source_routing::Equivalence,
                        >(&read_bounded(&file, 16_000_000)?)
                        .map_err(|e| e.to_string())?;
                        verified_language::source_routing::check_equivalent(
                            &module, &package, &evidence,
                        )
                    } else {
                        verified_language::source_routing::check(&module, &package)
                    }
                })
                .transpose()?;
            if route.is_none() && arg_value(&args, "--route-proof")?.is_some() {
                return Err("--route-proof requires --route".into());
            }
            if route.is_some() && (cmd != "build" || !matches!(target.as_str(), "webgpu" | "gpu")) {
                return Err("--route currently requires build --target webgpu or gpu".into());
            }
            if target == "javascript" {
                if cmd != "build" {
                    return Err("JavaScript requires build --target javascript".into());
                }
                if let Some(line) = cache.and_then(|request| request.checked_javascript(checked)) {
                    print!("{line}");
                    return Ok(());
                }
                let (emission, data_receipt) = if let Some(packet) = arg_value(&args,"--data-images")? {
                    let images = verified_language::data_image_packets::load(checked, Path::new(&packet))?;
                    let (emission, receipt) = verified_language::runtime::emit_javascript_data_images_with_metadata(checked, &images, Path::new(&out), js_metadata)?;
                    (emission, Some(receipt))
                } else if let Some(selected) = &semantic_selection {
                    (verified_language::javascript::lower_selected_with_metadata(selected, js_metadata)?, None)
                } else {
                    (verified_language::javascript::lower_with_metadata(checked, js_metadata)?, None)
                };
                if data_receipt.is_none() {
                    if let Some(seed)=&initial {verified_language::initial_state::javascript(Path::new(&out),&emission.javascript,seed)?;}
                    else {write(&out, &emission.javascript)?;}
                }
                // The linked interface can dwarf the executable. Transfer the
                // manifest directly and stream the plan without cloning the
                // descriptor tree or retaining a second full file in memory.
                drop(emission.javascript);
                let mut plan = serde_json::json!({"source":path,"target":target,"backend":null,"semantic_selection":semantic_selection.as_ref().map(|s|s.evidence()),"semantic_package":semantic_selection.as_ref().map(|s|s.package()),"checked_replacement":replacement,"checked_implementation":implementation,"applied_rule_ids":used,"initial_state":initial_metadata,"input_core_sha256":input_core_sha256,"selected_core_sha256":selected_core_sha256,"trust":"checked transformations; JavaScript emission and engine remain trusted"});
                plan["backend"] = emission.manifest;
                if let Some(receipt) = data_receipt { plan["data_images"] = receipt; }
                let file = fs::File::create(format!("{out}.plan.json")).map_err(|e| e.to_string())?;
                let mut writer = std::io::BufWriter::with_capacity(64 * 1024, file);
                serde_json::to_writer_pretty(&mut writer, &plan).map_err(|e| e.to_string())?;
                std::io::Write::flush(&mut writer).map_err(|e| e.to_string())?;
                drop(writer);
                drop(plan);
                if let Some(maps)=&maps { maps.javascript(Path::new(&out))?; }
                verified_language::build_cache::record_applied_rules(used.len());
                println!(
                    "{}",
                    verified_language::build_cache::javascript_notice(&out, used.len())
                );
                return Ok(());
            }
            if target == "webgpu" || target == "gpu" {

                if let Some(route) = &route {
                    verified_language::runtime::emit_routed_with_limits(route, Path::new(&out), gpu_limits)?;
                } else if let Some(selected) = &semantic_selection {
                    verified_language::runtime::emit_selected_with_limits(selected, Path::new(&out), gpu_limits)?;
                } else {
                    verified_language::runtime::emit_gpu_with_limits(&p, Path::new(&out), gpu_limits)?;
                }
                if let Some(seed)=&initial {verified_language::initial_state::gpu(Path::new(&out),seed)?;}

                let manifest: serde_json::Value = serde_json::from_slice(
                    &fs::read(Path::new(&out).join("manifest.json")).map_err(|e| e.to_string())?,
                )
                .map_err(|e| e.to_string())?;
                if manifest["runtime_abi"] == "ink-module-v1" {
                    let cargo = arg_value(&args, "--cargo")?
                        .or_else(|| std::env::var("INK_CARGO").ok())
                        .unwrap_or_else(|| "cargo".into());
                    verified_language::runtime::toolchain::complete_program(&Path::new(&out).join("cpu"),true,&Path::new(&out).join("cpu/compiled_state.wasm"),&cargo)?;
                    for f in manifest["functions"].as_array().unwrap() {
                        if let Some(folder) = f["bundle"].as_str() {
                            let dir = Path::new(&out).join(folder);
                            let _module = core::CheckedModule::from_bytes(
                                &fs::read(dir.join("core.json")).map_err(|e| e.to_string())?,
                            )?;
                            verified_language::runtime::toolchain::gpu_cpu_wasm(&dir.join("cpu"),&dir.join("cpu.wasm"))?;
                        }
                    }
                } else {
                    verified_language::runtime::toolchain::gpu_cpu_wasm(&Path::new(&out).join("cpu"),&Path::new(&out).join("cpu.wasm"))?;
                }
                let mut plan = serde_json::json!({"source":path,"target":target,"semantic_selection":semantic_selection.as_ref().map(|s|s.evidence()),"semantic_package":semantic_selection.as_ref().map(|s|s.package()),"checked_replacement":replacement,"checked_implementation":implementation,"applied_rule_ids":used,"database_lock":serde_json::Value::Null,"database_closure":serde_json::Value::Null,"initial_state":initial_metadata,"input_core_sha256":input_core_sha256,"selected_core_sha256":selected_core_sha256,"checked_source_route":route.as_ref().map(|r|r.package()),"source_route_equivalence":route.as_ref().and_then(|r|r.equivalence()),"trust":"GPU backend and physical routing remain trusted; see manifest.json"});
                if let Some(limit)=gpu_limits.max_grouped_scalar_float_ops {
                    plan["gpu_compile_limits"]=serde_json::json!({"max_grouped_scalar_float_ops":limit});
                }
                write(
                    &format!("{out}/plan.json"),
                    &serde_json::to_string_pretty(&plan).map_err(|e| e.to_string())?,
                )?;
                if let Some(maps)=&maps {maps.gpu(Path::new(&out))?;}
                if route.is_some() {
                    println!("wrote checked source graph, Wasm/WebGPU and native Rust/wgpu hosts to {out}; placements supplied externally, GPU failures retain compiled CPU fallback");
                } else {
                    println!("wrote WebGPU/Wasm bundle and native wgpu project to {out}; GPU selection is measured by the host runtime");
                }
                return Ok(());
            }
            return Err(format!("unsupported target {target}"));
        }
        _ => return Err(format!("unknown command {cmd}")),
    }
    Ok(())
}
#[global_allocator]
static CLI_HEAP: verified_language::sandbox::process::WorkerHeap = verified_language::sandbox::process::WorkerHeap::new();

fn main() -> ExitCode {
    // An isolated worker runs untrusted input under its own memory limit, on
    // the ordinary stack. Everything else gets the compiler's.
    let worker=env::args().nth(1).is_some_and(|s|s=="sandbox")&&env::args().nth(2).is_some_and(|s|s=="worker");
    let code=if worker {command()} else {
        match ink_core::nesting::with_compiler_stack(command) {
            Ok(code)=>code,
            Err(e)=>{
                eprintln!("error: could not start the compiler: {e}");
                ExitCode::FAILURE
            }
        }
    };
    // INK_ALLOC_STATS: one line of counts for an ordinary command, taken
    // before the line itself is formatted.
    if let Some(stats)=CLI_HEAP.allocation_stats() {
        eprintln!("{}",serde_json::json!({"ink_alloc_stats":stats}));
    }
    code
}

fn command() -> ExitCode {
    let args:Vec<_>=env::args().skip(1).collect();
    if !CLI_HEAP.prepare_cli(&args) {
        eprintln!("error: invalid or exhausted worker heap at startup");
        return ExitCode::FAILURE;
    }
    // Off unless INK_BUILD_CACHE names a directory; see build_cache.
    let mut cached=verified_language::build_cache::Request::open(&args);
    if let Some(stdout)=cached.as_ref().and_then(|request|request.restore()) {
        print!("{stdout}");
        return ExitCode::SUCCESS;
    }
    if args.first().is_some_and(|s|s=="check")&&args.iter().any(|s|s=="--json"){
        let files:Vec<_>=args[1..].iter().filter(|s|*s!="--json").collect();
        let path=files.first().map(Path::new);
        let result=if let Some(root)=path.filter(|_|files.len()==1&&args.len()==3) {
            verified_language::development::check(root)
        }else{Err("expected ink check SOURCE --json".into())};
        return match result {
            Ok(v)=>{
                let line=format!("{v}\n");
                print!("{line}");
                if let Some(request)=&cached {request.store(Some(&line));}
                ExitCode::SUCCESS
            }
            Err(e)=>{
                let diagnostic=verified_language::development::diagnostic(&e,path);
                println!("{}",serde_json::json!({"format":1,"ok":false,"diagnostics":[diagnostic]}));
                ExitCode::FAILURE
            }
        }
    }
    match run(cached.as_mut()) {
        Ok(()) => {
            if let Some(request)=&cached {request.store(None);}
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
