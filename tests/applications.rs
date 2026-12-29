//! Check bundle construction on hosts without a GPU. Driver, native window and
//! browser replay tests have separate, explicit launchers in docs/applications.md.
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};
const SOURCE: &str = "examples/graphics/application.ink";
const FIELD: &str = "examples/graphics/field.ink";
const ESTUARY: &str = "examples/graphics/estuary.ink";
struct Temp(PathBuf);
impl Temp {
    fn new(label: &str) -> Self {
        let root = Path::new("build").join(format!(
            "ink-app-{}-{label}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        Self(root)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn run(args: &[&str], out: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ink"))
        .args(args)
        .arg("-o")
        .arg(out)
        .output()
        .unwrap()
}
fn success(args: &[&str], out: &Path) {
    let result = run(args, out);
    assert!(
        result.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&result.stderr)
    )
}
fn reject(args: &[&str], out: &Path, phrase: &str) {
    let result = run(args, out);
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(
        !result.status.success() && error.contains(phrase),
        "{args:?} expected {phrase:?}, got {error:?}"
    );
    assert!(!out.exists(), "errors must not publish a partial bundle");
}
fn json(path: PathBuf) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}
fn web(source: &str) -> [&str; 8] {
    [
        "build-app",
        source,
        "configuration",
        "step",
        "--frame",
        "frame",
        "--target",
        "web",
    ]
}
#[test]
fn guarded_storage_is_opt_in_and_bound_to_the_packaged_application() {
    let temp = Temp::new("guard-storage");
    let mut args = web(SOURCE).to_vec();
    let ordinary = temp.0.join("ordinary");
    success(&args, &ordinary);
    assert!(json(ordinary.join("app.json"))
        .get("guarded_storage")
        .is_none());
    args.extend(["--guard-storage", "world.slot,save-1"]);
    let guarded = temp.0.join("guarded");
    success(&args, &guarded);
    let app = json(guarded.join("app.json"));
    assert_eq!(
        app["guarded_storage"],
        serde_json::json!(["save-1", "world.slot"])
    );
    let module = fs::read_to_string(guarded.join("web/manifest.mjs")).unwrap();
    let raw = module
        .trim()
        .strip_prefix("export default ")
        .unwrap()
        .strip_suffix(';')
        .unwrap();
    assert_eq!(serde_json::from_str::<Value>(raw).unwrap(), app);
    let long = "a".repeat(97);
    for invalid in [
        "", "a,", ",a", "a,a", "a..b", "../save", ".dot", "a b", "β", &long,
    ] {
        *args.last_mut().unwrap() = invalid;
        reject(&args, &temp.0.join("bad"), "--guard-storage");
    }
    args.extend(["--guard-storage", "again"]);
    reject(&args, &temp.0.join("repeated"), "repeated argument");
}

#[test]
fn cached_applications_refresh_assets_and_recover_after_damage() {
    let temp = Temp::new("cache-app");
    let source = temp.0.join("swatch.ink");
    fs::copy(SOURCE, &source).unwrap();
    let assets = temp.0.join("settings.bin");
    fs::copy("examples/graphics/settings.bin", &assets).unwrap();
    let cache = temp.0.join("cache");
    let build = |name: &str, decision: &str| {
        let out = temp.0.join(name);
        let result = Command::new(env!("CARGO_BIN_EXE_ink"))
            .args(web(source.to_str().unwrap()))
            .arg("-o")
            .arg(&out)
            .env("INK_BUILD_CACHE", &cache)
            .env("INK_BUILD_CACHE_LOG", "1")
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&result.stderr);
        assert!(result.status.success() && log.contains(decision), "{log}");
        (
            fs::read(out.join("web/model.mjs")).unwrap(),
            json(out.join("app.json")),
        )
    };
    let (model, first) = build("one", "miss app-javascript");
    let mut data = fs::read(&assets).unwrap();
    data[0] ^= 1;
    fs::write(&assets, data).unwrap();
    let (second, changed) = build("two", "hit app-javascript");
    assert_eq!(model, second);
    assert_ne!(first["assets"], changed["assets"]);
    let folder = cache.join("ink-emissions-v1/app-javascript");
    let entry = fs::read_dir(folder)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::write(entry, b"truncated").unwrap();
    assert_eq!(model, build("three", "damaged app-javascript").0);
    assert_eq!(model, build("four", "hit app-javascript").0);
    let edited = fs::read_to_string(&source)
        .unwrap()
        .replace("org.ink.swatch", "org.ink.other");
    fs::write(&source, edited).unwrap();
    assert_ne!(first["id"], build("five", "miss app-javascript").1["id"]);
}

#[test]
fn cached_rust_projects_bind_storage_and_rewrite_requested_outputs() {
    let temp = Temp::new("cache-rust");
    let cache = temp.0.join("cache");
    let build = |name: &str, storage: &str, decision: &str| {
        let out = temp.0.join(name);
        let result = Command::new(env!("CARGO_BIN_EXE_ink"))
            .args([
                "build",
                SOURCE,
                "--target",
                "rust",
                "--table-storage",
                storage,
                "-o",
            ])
            .arg(&out)
            .env("INK_BUILD_CACHE", &cache)
            .env("INK_BUILD_CACHE_LOG", "1")
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&result.stderr);
        assert!(result.status.success() && log.contains(decision), "{log}");
        fs::read(out.join("src/lib.rs")).unwrap()
    };
    let a = build("one", "ordered", "miss rust-project");
    let b = build("two", "ordered", "hit rust-project");
    assert_eq!(a, b);
    let c = build("three", "indexed-slots", "miss rust-project");
    assert_ne!(a, c);
    assert_eq!(c, build("four", "indexed-slots", "hit rust-project"));
}

#[test]
fn temporary_build_roots_share_outputs_but_revalidate_edited_graphics() {
    let temp = Temp::new("graphs");
    let cache = temp.0.canonicalize().unwrap().join("cache");
    let shader = fs::read_to_string(SOURCE).unwrap();
    let build = |dir: &str, graphics: &str, success: bool| {
        let path = temp.0.join(dir);
        fs::create_dir(&path).unwrap();
        fs::copy(SOURCE, path.join("game.ink")).unwrap();
        fs::copy("examples/graphics/settings.bin", path.join("settings.bin")).unwrap();
        fs::write(path.join("graphics.ink"), graphics).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_ink"))
            .current_dir(&path)
            .args(web("game.ink"))
            .args(["--graphics", "graphics.ink", "-o", "result"])
            .env("INK_BUILD_CACHE", &cache)
            .env("INK_BUILD_CACHE_LOG", "1")
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(output.status.success(), success, "{log}");
        assert_eq!(path.join("result").is_dir(), success);
        log
    };
    let cold = build("a", &shader, true);
    assert!(
        cold.contains("miss app-javascript") && cold.contains("miss app-graphics"),
        "{cold}"
    );
    let warm = build("b", &shader, true);
    assert!(
        warm.contains("hit app-javascript") && warm.contains("hit app-graphics"),
        "{warm}"
    );
    assert_eq!(
        json(temp.0.join("a/result/app.json")),
        json(temp.0.join("b/result/app.json"))
    );
    let edit = build("c", &shader.replace("fn paint()", "fn other()"), false);
    assert!(
        edit.contains("hit app-javascript") && edit.contains("miss app-graphics"),
        "{edit}"
    );
}

#[test]
fn subviews_keep_order_across_uploads_and_the_previous_last_command() {
    let tmp = Temp::new("subviews");
    let src = tmp.0.join("swatch.ink");
    let source = fs::read_to_string(SOURCE).unwrap().replace(
        r#"app.upload("settings",[Current.color,input.sequence,0,0])"#,
        r#"app.upload("settings",[0,0,0,0]),
        app.subview([app.Region{x:48,y:0,width:48,height:64}]),
        app.upload("settings",[1]),
        app.subview([app.Region{x:12,y:16,width:72,height:16}]),
        app.upload("settings",[2]),
        app.volume(9,0.5)"#,
    );
    fs::write(&src, source).unwrap();
    fs::copy("examples/graphics/settings.bin", tmp.0.join("settings.bin")).unwrap();
    let out = tmp.0.join("bundle");
    let mut args = web(src.to_str().unwrap());
    if std::env::var_os("INK_TEST_SUBVIEW_GPU").is_some() {
        args[7] = "all";
    }
    success(&args, &out);
    let check = Command::new("node")
        .current_dir(&out)
        .args([
            "--input-type=module",
            "-e",
            r#"
            import assert from 'node:assert/strict';
            import {replay} from './web/model-host.mjs';
            import {readFileSync} from 'node:fs';
            const {frames}=await replay([{sequence:0,dt:0,events:[]}],
                {read:url=>new Uint8Array(readFileSync(url))});
            const upload=words=>({type:'Upload',value:{name:'settings',words}});
            assert.deepEqual(frames[0].commands,[
                upload([0,0,0,0]),
                {type:'Subview',value:[{x:48,y:0,width:48,height:64}]},
                upload([1]),
                {type:'Subview',value:[{x:12,y:16,width:72,height:16}]},
                upload([2]),{type:'Volume',value:{id:9,gain:0.5}},
            ]);
            assert.equal(frames[0].present,true);
        "#,
        ])
        .output()
        .unwrap();
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    if std::env::var_os("INK_TEST_SUBVIEW_GPU").is_some() {
        check_native_subviews(&out);
    }
}

fn check_native_subviews(out: &Path) {
    let input = out.join("subview-input.json");
    fs::write(
        &input,
        r#"[{"sequence":0,"dt":0.0,"events":[]},{"sequence":1,"dt":0.016,"events":[]}]"#,
    )
    .unwrap();
    let bin = out
        .join("bin")
        .join(format!("ink-application{}", std::env::consts::EXE_SUFFIX));
    let mut baseline = None;
    for mode in ["--replay", "--replay-recovery"] {
        let dir = out.join(&mode[2..]);
        let result = Command::new(&bin)
            .arg(mode)
            .arg(&input)
            .arg(&dir)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{mode} {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let data = json(dir.join("replay.json"));
        assert_eq!(data["summary"]["recovered"], mode == "--replay-recovery");
        let snapshot = fs::read(dir.join("model.snapshot")).unwrap();
        assert_eq!(baseline.get_or_insert_with(|| snapshot.clone()), &snapshot);
        let frames = data["pixels"].as_array().unwrap();
        assert_eq!(frames.len(), 2);
        for frame in frames {
            let pixels = fs::read(dir.join(frame["path"].as_str().unwrap())).unwrap();
            assert_eq!(pixels.len(), 96 * 64 * 4);
            for (i, pixel) in pixels.chunks_exact(4).enumerate() {
                let (x, y) = (i % 96, i / 96);
                let rgba = if (12..84).contains(&x) && (16..32).contains(&y) {
                    [0, 255, 0, 255]
                } else if x >= 48 {
                    [255, 0, 0, 255]
                } else {
                    [0, 0, 255, 255]
                };
                assert_eq!(pixel, rgba, "{mode} at ({x}, {y})");
            }
        }
    }
}

fn check_storage_packet(out: &Path) {
    let output = Command::new("node")
        .current_dir(out)
        .args([
            "--input-type=module",
            "-e",
            r#"
            import assert from 'node:assert/strict';
            import {createModel} from './web/model-host.mjs';
            import {readFileSync} from 'node:fs';
            const app=await createModel({read:url=>new Uint8Array(readFileSync(url))});
            try {
                const {storageBytes}=await import('./web/platform.mjs');
                assert.equal(storageBytes,4*1024*1024);
                const full=Array(storageBytes).fill(255);
                const event={type:'Completion',value:{token:23,result:{Ok:full}}};
                const original=app.version;
                const frame=await app.step({sequence:0,dt:0,events:[event]});
                assert.notEqual(frame.version,original);
                assert.equal(frame.present,true);
                // No state mutation if an invalid aggregate packet bypasses the input queue.
                await assert.rejects(app.step({sequence:1,dt:0,events:[event,event]}));
                full.fill(0);
                await assert.rejects(app.step({sequence:1,dt:0,events:[event,event]}),/input limit for completion data/);
                assert.equal(app.version,frame.version);
                const next=await app.step({sequence:1,dt:0,events:[]});
                assert.notEqual(next.version,frame.version);
            } finally {app.close();}
            "#,
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn commands_events_and_replay_match_the_independent_model() {
    let tmp = Temp::new("web");
    for (source, name) in [(SOURCE, "swatch"), (FIELD, "field"), (ESTUARY, "estuary")] {
        let out = tmp.0.join(name);
        success(&web(source), &out);
        let receipt = json(out.join("app.json"));
        assert_eq!(receipt["web_cpu"], "javascript");
        let model = fs::read_to_string(out.join("web/model.mjs")).unwrap();
        assert!(model.contains("export function createState("));
        // Helpers are callable by actions without paying for each private
        // signature, value codec, and destination a second time at startup.
        for symbol in ["export const metadata =", "const __inputTypes=", "export const functionsInto=",
                       "export const valueCodecs=", "function __into0("] {
            assert!(!model.contains(symbol), "unexpected application export {symbol}");
        }
        assert_eq!(receipt["web_transfer"], "json");
        if source == FIELD {
            check_storage_packet(&out);
        }
        assert_eq!(receipt["timed"], source != FIELD);
        assert!(receipt.get("rust_borrows").is_none());
        assert!(out.join("web/queue.mjs").is_file());
        assert!(out.join("web/gamepad.mjs").is_file());
        let digest = receipt["assets"][0]["sha256"].as_str().unwrap();
        assert!(out.join("web/assets").join(digest).is_file());
        assert_eq!(receipt["shader_sha256"].as_str().unwrap().len(), 64);
        assert!(!out.join("native").exists());
        let output = Command::new("node")
            .arg("tools/compare_application_replays.mjs")
            .arg(&out)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let previous = fs::read(out.join("app.json")).unwrap();
        assert!(!run(&web(source), &out).status.success());
        assert_eq!(previous, fs::read(out.join("app.json")).unwrap());
    }
}
#[test]
fn render_reads_large_emitted_shaders_under_the_application_limit() {
    let tmp = Temp::new("shader-input");
    let inline = tmp.0.join("inline");
    success(&["build-render", SOURCE, "frame"], &inline);
    let file = tmp.0.join("large.wgsl");
    let mut shader = fs::read(inline.join("shader.wgsl")).unwrap();
    shader.extend_from_slice(b"\n// ");
    shader.resize(2 * 1024 * 1024, b' ');
    fs::write(&file, &shader).unwrap();
    let args = ["build-render", SOURCE, "frame", "--shader", file.to_str().unwrap()];
    let external = tmp.0.join("external");
    success(&args, &external);
    assert_eq!(json(inline.join("frame.json")), json(external.join("frame.json")));
    assert!(fs::read(external.join("shader.wgsl")).unwrap() == shader);

    fs::OpenOptions::new().write(true).open(&file).unwrap()
        .set_len(verified_language::graphics::MAX_EXTERNAL_WGSL_BYTES as u64 + 1)
        .unwrap();
    reject(&args, &tmp.0.join("too-large"), "input exceeds size limit");
}
#[test]
fn shader_graph_lowerings_and_separate_render_entries() {
    let tmp = Temp::new("shader");
    let mut identity = None;
    for target in ["wgsl", "webgl2", "msl", "hlsl", "spirv"] {
        let out = tmp.0.join(target);
        success(&["emit-shader", FIELD, "--target", target], &out);
        let desc = json(out.join("shader.json"));
        assert_eq!(desc["target"], target);
        assert_eq!(desc["entries"].as_array().unwrap().len(), 3);
        assert!(!desc["origins"].as_array().unwrap().is_empty());
        if let Some(id) = identity.replace(desc["wgsl_sha256"].clone()) {
            assert_eq!(id, desc["wgsl_sha256"]);
        }
        for file in desc["files"].as_array().unwrap() {
            assert!(out.join(file.as_str().unwrap()).metadata().unwrap().len() > 20);
        }
    }
    let out = tmp.0.join("inline");
    success(&["build-render", SOURCE, "frame"], &out);
    let external = tmp.0.join("external");
    success(
        &["build-render", SOURCE, "frame", "--graphics", SOURCE],
        &external,
    );
    assert_eq!(
        json(out.join("frame.json")),
        json(external.join("frame.json"))
    );
    reject(
        &[
            "build-render",
            SOURCE,
            "frame",
            "--graphics",
            SOURCE,
            "--shader",
            "unknown",
        ],
        &tmp.0.join("duplicate"),
        "either",
    );
}
#[test]
fn asset_streaming_hashes_chunks_and_cleans_failed_stages() {
    use sha2::{Digest, Sha256};

    let tmp = Temp::new("stream");
    let dir = tmp.0.join("source");
    fs::create_dir(&dir).unwrap();
    let file = dir.join("app.ink");
    let out = tmp.0.join("bundle");
    let args = web(file.to_str().unwrap());
    let source = fs::read_to_string(SOURCE).unwrap().replace(
        r#"path:"settings.bin"}]"#,
        r#"path:"settings.bin"},app.Asset{name:"first",path:"large.bin"},app.Asset{name:"second",path:"large.bin"}]"#,
    );
    fs::write(&file, source).unwrap();
    fs::write(dir.join("settings.bin"), [0u8; 16]).unwrap();
    let path = dir.join("large.bin");
    for length in [0, 128 * 1024 * 1024 + 4] {
        fs::File::create(&path).unwrap().set_len(length).unwrap();
        reject(&args, &out, "empty or oversized asset");
        assert_eq!(fs::read_dir(&tmp.0).unwrap().count(), 1);
    }
    let bytes: Vec<u8> = (0..65_548).map(|i| (i % 239) as u8).collect();
    fs::write(&path, &bytes).unwrap();
    success(&args, &out);
    let receipt = json(out.join("app.json"));
    let assets = receipt["assets"].as_array().unwrap();
    assert_eq!(assets.len(), 3);
    let hash = |b: &[u8]| format!("{:x}", Sha256::digest(b));
    let digest = hash(&bytes);
    for asset in &assets[1..] {
        assert_eq!(asset["size"], bytes.len());
        assert_eq!(asset["sha256"], digest);
        assert_eq!(
            asset["chunks"],
            serde_json::json!([hash(&bytes[..65_536]), hash(&bytes[65_536..])])
        );
    }
    for directory in ["assets", "web/assets"] {
        let entries = out.join(directory);
        assert_eq!(fs::read_dir(&entries).unwrap().count(), 2);
        assert_eq!(fs::read(entries.join(&digest)).unwrap(), bytes);
    }
}

#[test]
fn only_checked_asset_and_entry_bindings_are_published() {
    let tmp = Temp::new("assets");
    let dir = tmp.0.join("source");
    fs::create_dir(&dir).unwrap();
    fs::write(tmp.0.join("outside"), [0u8; 16]).unwrap();
    let file = dir.join("app.ink");
    let out = tmp.0.join("bundle");
    let args = web(file.to_str().unwrap());
    let source = fs::read_to_string(SOURCE).unwrap();
    fs::write(&file, source.replace("settings.bin", "../outside")).unwrap();
    reject(&args, &out, "escapes");
    fs::write(&file, &source).unwrap();
    fs::write(dir.join("settings.bin"), [0u8; 5]).unwrap();
    reject(&args, &out, "little-endian words");
    fs::write(dir.join("settings.bin"), [0u8; 4]).unwrap();
    reject(&args, &out, "settings");
    fs::write(dir.join("settings.bin"), [0u8; 16]).unwrap();
    fs::write(
        &file,
        source.replace(
            "uniform settings:Vec4<u32>",
            "uniform settings:Vec4<Broken>",
        ),
    )
    .unwrap();
    reject(&args, &out, "graphics");
    let mut invalid = web(SOURCE);
    invalid[2] = "frame";
    reject(&invalid, &out, "configuration");
    invalid = web(SOURCE);
    invalid[3] = "frame";
    reject(&invalid, &out, "step");
    let mut wrong = web(SOURCE).to_vec();
    wrong.extend(["--web-transfer", "words"]);
    reject(&wrong, &out, "build-app");
    fs::write(
        &file,
        source.replace(
            "audio:[]",
            "audio:[app.Asset{name:\"click\",path:\"settings.bin\"}]",
        ),
    )
    .unwrap();
    reject(&args, &out, "audio");
}
#[test]
fn depth_passes_require_a_matching_target_and_initialized_attachment() {
    let tmp = Temp::new("depth");
    let file = tmp.0.join("field.ink");
    fs::copy("examples/graphics/field.bin", tmp.0.join("field.bin")).unwrap();
    let source = fs::read_to_string(FIELD)
        .unwrap()
        .replace("module Field;", "module Field; import \"std:depth\" as depth;")
        .replace("render.Frame", "depth.Frame")
        .replace(
            "passes:[fill,copy]",
            "passes:[depth.layer(fill,depth.Depth.Clear),
                depth.layer(copy,depth.Depth.Write),
                depth.layer(copy,depth.Depth.Test),
                depth.layer(copy,depth.Depth.Disabled)]",
        );
    let args = web(file.to_str().unwrap());
    fs::write(&file, &source).unwrap();
    let out = tmp.0.join("valid");
    success(&args, &out);
    let app = json(out.join("app.json"));
    let passes = &app["frame"]["passes"];
    assert_eq!(passes[0]["depth"], "Clear");
    assert_eq!(passes[1]["depth"], "Write");
    assert_eq!(passes[2]["depth"], "Test");
    assert!(passes[3].get("depth").is_none());
    assert_eq!(app["frame"], json(out.join("render/frame.json")));
    for mode in ["Test", "Write", "Disabled"] {
        let first = source.replace("Depth.Clear", &format!("Depth.{mode}"));
        fs::write(&file, first).unwrap();
        reject(&args, &tmp.0.join("invalid"), "prior Clear");
    }
    fs::write(&file, source.replace("scale:1", "scale:2")).unwrap();
    reject(&args, &tmp.0.join("invalid"), "same extent");
    let scaled = source
        .replace("scale:1", "scale:2")
        .replace("copy,depth.Depth.Write", "copy,depth.Depth.Clear");
    fs::write(&file, scaled).unwrap();
    success(&args, &tmp.0.join("scaled"));

    let sized = source
        .replace("depth.Frame", "depth.SizedFrame")
        .replace(
            r#"render.Texture{name:"grid",scale:1,format:render.TextureFormat.Rgba8Unorm}"#,
            r#"depth.fixed("grid",512,512,render.TextureFormat.Rgba8Unorm)"#,
        );
    // Both targets happen to be 512x512 on launch. Their depth state
    // must remain independent, including after a presentation resize.
    fs::write(&file, &sized).unwrap();
    reject(&args, &tmp.0.join("invalid"), "same extent");
    let independent = sized
        .replace("copy,depth.Depth.Write", "copy,depth.Depth.Clear")
        .replace(
            "copy,depth.Depth.Test",
            "fill,depth.Depth.Write),depth.layer(copy,depth.Depth.Test",
        );
    fs::write(&file, &independent).unwrap();
    let out = tmp.0.join("fixed");
    success(&args, &out);
    let app = json(out.join("app.json"));
    assert_eq!(app["frame"]["textures"][0]["size"]["width"], 512);
    assert_eq!(app["frame"]["textures"][0]["size"]["height"], 512);
    assert_eq!(app["frame"], json(out.join("render/frame.json")));
    // The opt-in portable format must survive both the application and
    // render manifests. Backends decide the actual attachment at allocation.
    let portable = independent.replace(
        "TextureFormat.Rgba8Unorm",
        "TextureFormat.Rgba16FloatOr8Unorm",
    );
    fs::write(&file, portable).unwrap();
    let preferred = tmp.0.join("portable");
    success(&args, &preferred);
    let app = json(preferred.join("app.json"));
    assert_eq!(app["frame"]["textures"][0]["format"], "Rgba16FloatOr8Unorm");
    assert_eq!(app["frame"], json(preferred.join("render/frame.json")));
    let rectangular = independent.replace("512,512,", "1280,720,");
    fs::write(&file, &rectangular).unwrap();
    success(&args, &tmp.0.join("rectangular"));
    for invalid in ["0,720,", "1280,0,", "16385,1,", "1,4294967295,"] {
        fs::write(&file, rectangular.replace("1280,720,", invalid)).unwrap();
        reject(&args, &tmp.0.join("invalid"), "invalid or duplicate render texture grid");
    }
    let ambiguous = independent.replace(
        r#"depth.fixed("grid",512,512,render.TextureFormat.Rgba8Unorm)"#,
        r#"depth.SizedTexture{name:"grid",scale:2,format:render.TextureFormat.Rgba8Unorm,
            size:Some(depth.PixelSize{width:512,height:512})}"#,
    );
    fs::write(&file, ambiguous).unwrap();
    reject(&args, &tmp.0.join("invalid"), "invalid or duplicate render texture grid");
}

#[test]
fn imported_graphics_have_checked_names() {
    let catalog = verified_language::development::index::reference("sample_nearest");
    assert!(catalog["standard"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["path"] == "std:graphics" && s["name"] == "sample_nearest"));
    let tmp = Temp::new("import");
    let helper = tmp.0.join("base.ink");
    let file = tmp.0.join("app.ink");
    let out = tmp.0.join("shader");
    fs::write(
        helper,
        "module Base; graphics { fn red()->f32 { return 1.0; } }",
    )
    .unwrap();
    let src = r#"module Top; import "./base.ink" as b;
        graphics { @fragment @location(0) fn tint()->Vec4<f32>{
            return Vec4<f32>(b.red(),0.0,0.0,1.0);
        } }"#;
    fs::write(&file, src.replace("b.red", "b.unknown")).unwrap();
    let args = ["emit-shader", file.to_str().unwrap(), "--source-map"];
    reject(&args, &out, "unknown graphics member");
    fs::write(file.clone(), src).unwrap();
    success(&args, &out);
    let desc = json(out.join("shader.json"));
    assert_eq!(desc["origins"].as_array().unwrap().len(), 2);
    let m = json(out.join("shader.wgsl.map"));
    assert!(m["names"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s == "Base.red"));
    assert!(m["names"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s == "Top.tint"));
    assert_eq!(m["sourcesContent"].as_array().unwrap().len(), 2);
}

#[test]
fn qualified_graphics_resources_are_visible_only_in_their_declaring_module() {
    let tmp = Temp::new("resource-import");
    let app = tmp.0.join("app.ink");
    fs::write(
        tmp.0.join("images.ink"),
        r#"module Images;
        graphics {
            record Params { amount:Vec4<f32>, }
            @group(0) @binding(0) texture atlas:Texture2D<f32>;
            @group(0) @binding(1) sampler linear:Sampler;
            @group(0) @binding(2) uniform config:Params;
            @group(0) @binding(3) storage palette:Array<u32>;
            @group(0) @binding(4) var<storage,read> offsets:Array<u32>;
            fn local()->f32 {var inside=1.0;return inside;}
        }"#,
    )
    .unwrap();
    let src = r#"module Main;
        import "./images.ink" as img;
        graphics {
            @group(0) @binding(5) texture different:Texture2D<f32>;
            @fragment @location(0) fn tint()->Vec4<f32>{
                let i=img.offsets[0u];
                return textureSampleLevel(img.atlas,img.linear,Vec2<f32>(0.5),0.0)
                    *img.config.amount*f32(img.palette[i]);
            }
        }"#;
    let args = ["emit-shader", app.to_str().unwrap(), "--target", "wgsl"];
    for invalid in ["different", "amount", "inside"] {
        fs::write(&app, src.replace("img.atlas", &format!("img.{invalid}"))).unwrap();
        reject(&args, &tmp.0.join(invalid), "unknown graphics member");
    }
    fs::write(&app, src).unwrap();
    success(&args, &tmp.0.join("shader"));
}

#[test]
fn shader_maps_cover_all_backends_and_real_entry_offsets() {
    use sha2::{Digest, Sha256};
    let tmp = Temp::new("shader-maps");
    for (target, files) in [
        ("wgsl", vec!["shader.wgsl"]),
        ("msl", vec!["shader.metal"]),
        ("hlsl", vec!["shader.hlsl"]),
        ("spirv", vec!["shader.spv"]),
        (
            "webgl2",
            vec!["stage-0.glsl", "stage-1.glsl", "stage-2.glsl"],
        ),
    ] {
        let out = tmp.0.join(target);
        success(
            &["emit-shader", FIELD, "--target", target, "--source-map"],
            &out,
        );
        let meta = json(out.join("shader.json"));
        let mut entries = std::collections::BTreeSet::new();
        for file in files {
            let code = fs::read(out.join(file)).unwrap();
            let m = json(out.join(format!("{file}.map")));
            assert_eq!(
                m["x_ink"]["artifact_sha256"],
                format!("{:x}", Sha256::digest(&code))
            );
            for row in m["x_ink"]["entries"].as_array().unwrap() {
                let name = row["linked"].as_str().unwrap();
                assert_eq!(row["kind"], "shader");
                let source = m["sourcesContent"][row["source"].as_u64().unwrap() as usize]
                    .as_str()
                    .unwrap();
                let original = source
                    .lines()
                    .nth(row["original"][0].as_u64().unwrap() as usize)
                    .unwrap();
                let original_col = row["original"][1].as_u64().unwrap() as usize;
                assert!(original[original_col..].starts_with(name));
                assert!(entries.insert(name.to_owned()));
                let col = row["generated"][1].as_u64().unwrap() as usize;
                let line = row["generated"][0].as_u64().unwrap() as usize;
                if target == "spirv" {
                    assert_eq!(line, 0);
                    assert_eq!(col % 4, 0);
                    assert_eq!(&code[col..col + 4], &[54, 0, 5, 0]);
                } else {
                    let text = std::str::from_utf8(&code).unwrap();
                    let emitted = &text.lines().nth(line).unwrap()[col..];
                    match target {
                        "msl" | "hlsl" => {
                            let i = meta["entries"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .position(|v| v["name"] == name)
                                .unwrap();
                            assert!(emitted
                                .starts_with(meta["translated_entries"][i].as_str().unwrap()));
                        }
                        "webgl2" => {
                            assert!(emitted.starts_with("main("));
                            assert_eq!(
                                text,
                                json(out.join("shader-webgl2.json"))["stages"][name]["source"]
                            );
                        }
                        _ => assert!(emitted.starts_with(name)),
                    }
                }
            }
        }
        for name in ["screen", "field", "present"] {
            assert!(entries.contains(name), "{target} {name}");
        }
    }
    let out = tmp.0.join("render");
    success(
        &[
            "build-render",
            SOURCE,
            "frame",
            "--graphics",
            SOURCE,
            "--source-map",
        ],
        &out,
    );
    assert!(out.join("shader.wgsl.map").exists());
    reject(
        &[
            "build-render",
            SOURCE,
            "frame",
            "--shader",
            out.join("shader.wgsl").to_str().unwrap(),
            "--source-map",
        ],
        &tmp.0.join("raw"),
        "requires Ink graphics source",
    );
}

#[test]
fn app_maps_are_explicit_and_kept_outside_web_distributions() {
    let tmp = Temp::new("app-maps");
    let plain = tmp.0.join("plain");
    let mapped = tmp.0.join("mapped");
    success(&web(FIELD), &plain);
    let mut args = web(FIELD).to_vec();
    args.push("--source-map");
    success(&args, &mapped);
    assert!(!plain.join("debug").exists());
    assert!(mapped.join("debug/render/shader.wgsl.map").exists());
    assert!(mapped.join("debug/web/stage-0.glsl.map").exists());
    let cpu = json(mapped.join("debug/web/model.mjs.map"));
    assert!(cpu["names"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n == "Field.step"));
    for file in fs::read_dir(mapped.join("web")).unwrap() {
        let file = file.unwrap();
        if file.file_type().unwrap().is_file() {
            assert_eq!(
                fs::read(file.path()).unwrap(),
                fs::read(plain.join("web").join(file.file_name())).unwrap()
            );
        }
    }
    args.push("--source-map");
    reject(&args, &tmp.0.join("duplicate"), "build-app");
    if std::env::var_os("INK_TEST_WASM").is_some() {
        for transfer in ["json", "words"] {
            let mut args = web(FIELD).to_vec();
            args.extend([
                "--source-map",
                "--web-cpu",
                "wasm32",
                "--web-transfer",
                transfer,
            ]);
            let output = tmp.0.join(transfer);
            success(&args, &output);
            check_storage_packet(&output);
            assert!(!output.join("web/model.wasm.map").exists());
            assert!(output.join("debug/wasm/src/lib.rs.map").exists());
            let m = json(output.join("debug/web/model.wasm.map"));
            assert!(m["names"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n == "Field.step"));
        }
    }
}

#[test]
fn webgpu_queue_waits_for_real_completion() {
    let run = Command::new("node")
        .args([
            "--test",
            "runtime/tests/application-queue.mjs",
            "runtime/tests/application-gamepad.mjs",
            "runtime/tests/application-pointer.mjs",
            "runtime/tests/application-formats.mjs",
            "runtime/tests/application-storage.mjs",
        ])
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{} {}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
}

#[test]
fn rust_borrow_requests_are_explicit_and_bound_to_a_checked_carrier() {
    let tmp = Temp::new("borrows");
    let mut args = web(ESTUARY).to_vec();
    args.extend(["--rust-borrow", "cell.old"]);
    reject(
        &args,
        &tmp.0.join("wrong-target"),
        "needs a Rust or Rust-Wasm target",
    );
    for (name, error) in [
        ("cell", "expected --rust-borrow"),
        ("cell.clock", "no eligible immutable parameter"),
        ("absent.old", "no eligible immutable parameter"),
        ("cell.old,cell.old", "duplicate"),
        ("cell.old,", "empty"),
    ] {
        let mut args = web(ESTUARY).to_vec();
        args.extend(["--web-cpu", "wasm32", "--rust-borrow", name]);
        reject(&args, &tmp.0.join("invalid"), error);
    }
    if std::env::var_os("INK_TEST_WASM").is_none() {
        return;
    }
    let js = tmp.0.join("js");
    success(&web(ESTUARY), &js);
    let checked = tmp.0.join("checked");
    args.extend([
        "--web-cpu",
        "wasm32",
        "--web-transfer",
        "words",
        "--source-map",
    ]);
    success(&args, &checked);
    let receipt = json(checked.join("app.json"));
    let plan = &receipt["rust_borrows"]["plan"];
    assert_eq!(plan["input_core_sha256"], receipt["core_sha256"]);
    let expected = verified_language::physical::parameter_read_site("cell", "old").unwrap();
    assert_eq!(plan["borrow_reads"], serde_json::json!([expected]));
    let code = fs::read_to_string(checked.join("wasm/src/lib.rs")).unwrap();
    let implementation = code
        .lines()
        .find(|l| l.starts_with("pub fn function_l_evolve("))
        .unwrap();
    assert!(implementation.contains("self.ink_borrowed_function_l_cell("));
    assert!(!implementation.contains("l_old.clone()"));
    for path in ["debug/wasm/src/lib.rs.map", "debug/web/model.wasm.map"] {
        let map = json(checked.join(path));
        assert!(
            map["names"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n == "Estuary.cell"),
            "{path}"
        );
    }
    let run = Command::new("node")
        .arg("tools/compare_application_replays.mjs")
        .arg(&js)
        .arg(&checked)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
}

// Shader modules share one logical namespace, even for unrelated passes.
// Preserve public slots in frame/WebGL metadata and expose the actual Metal
// layout for each entry, including its low slots and reserved sizes buffer.
#[test]
fn sparse_shader_bindings_have_portable_per_entry_layouts() {
    let tmp = Temp::new("sparse");
    let file = tmp.0.join("wide.ink");
    let src = r#"
        module Wide;
        import "std:render" as r;
        fn binding(i:u32, name:String)->r.Binding {
            return r.Binding {slot:i,source:name,resource:r.Resource.ReadOnlyStorage,vertex:false,fragment:true};
        }
        fn frame()->r.Frame {
            return r.Frame {textures:[], passes:[r.Pass {
                vertex:"point",fragment:"color",topology:r.Topology.Triangles,blend:false,
                attachments:[r.clear("surface",255)],
                bindings:[binding(999,"far"),binding(0,"near"),binding(32,"other"),binding(30,"reserved")],
                draw:r.direct(3,1),
            }]};
        }
        graphics {
            @group(0) @binding(999) storage alphaData:Array<u32>;
            @group(0) @binding(32) storage blueData:Array<u32>;
            @group(0) @binding(30) storage redData:Array<u32>;
            @group(0) @binding(0) storage greenData:Array<u32>;
            @vertex @builtin(position)
            fn point()->Vec4<f32> {return Vec4<f32>(0.0,0.0,0.0,1.0);}
            @fragment @location(0)
            fn color()->Vec4<f32> {
                return Vec4<f32>(f32(redData[0u]),f32(greenData[0u]),f32(blueData[0u]),f32(alphaData[0u]));
            }
        }
    "#;
    fs::write(&file, src).unwrap();
    let source = file.to_str().unwrap();
    let out = tmp.0.join("render");
    success(&["build-render", source, "frame"], &out);
    let frame = json(out.join("frame.json"));
    assert_eq!(frame["passes"][0]["bindings"][3]["slot"], 999);
    for target in ["wgsl", "webgl2", "msl", "hlsl", "spirv"] {
        let out = tmp.0.join(target);
        success(&["emit-shader", source, "--target", target], &out);
        if target == "msl" {
            let info = json(out.join("shader.json"));
            let layout = &info["metal_bindings"];
            assert_eq!(layout["point"], serde_json::json!([]));
            for (i, id) in [0, 30, 32, 999].into_iter().enumerate() {
                let row = &layout["color"][i];
                assert_eq!(row["binding"], id);
                assert_eq!(row["kind"], "buffer");
                assert_eq!(row["index"], i);
            }
            let shader = fs::read_to_string(out.join("shader.metal")).unwrap();
            assert!(shader.contains("[[buffer(3)]]"));
            assert!(!shader.contains("[[buffer(999)]]"));
        } else if target == "webgl2" {
            let doc = json(out.join("shader-webgl2.json"));
            let rows = doc["stages"]["color"]["resources"].as_array().unwrap();
            assert!(rows.iter().any(|row| row["slot"] == 999));
        }
    }
    fs::write(&file, src.replace("999", "1000")).unwrap();
    reject(&["build-render", source, "frame"], &tmp.0.join("too-wide"), "invalid render binding 1000");
}

#[test]
fn native_application_types_resolve_before_staging() {
    let tmp = Temp::new("typed");
    let mut args = web(ESTUARY);
    let web_only = [&args[..], &["--native-typed"]].concat();
    reject(&web_only, &tmp.0.join("web"), "requires a native output");
    args[7] = "native";
    for (extra, message) in [
        (vec!["--native-typed", "--source-map"], "without --source-map"),
        (vec!["--native-typed", "--native-typed"], "repeated --native-typed"),
        (vec!["--native-share-records", "Estuary.Session"], "requires --native-typed"),
        (vec!["--rust-borrow-type", "Unknown.Session"], "unknown --rust-borrow-type"),
        (vec!["--rust-borrow-type", "Estuary.Session,"], "empty or duplicate"),
        (vec!["--native-typed", "--native-share-records", "Unknown.Session"], "unknown --native-share-records"),
        (vec!["--native-typed", "--native-share-records", "Estuary.Session,Estuary.Session"], "empty or duplicate"),
    ] {
        reject(&[&args[..], &extra].concat(), &tmp.0.join("invalid"), message);
    }
}

#[test]
fn native_instance_preparation_checks_storage_and_keeps_original_entries() {
    let tmp = Temp::new("instances");
    let source = tmp.0.join("estuary.ink");
    let original = fs::read_to_string(ESTUARY).unwrap();
    for file in ["field.bin", "chime.wav"] {
        fs::copy(Path::new(ESTUARY).with_file_name(file), tmp.0.join(file)).unwrap();
    }
    let mut args = web(source.to_str().unwrap()).to_vec();
    args[7] = "native";
    args.extend(["--native-typed", "--native-share-records", "Estuary.Session",
                 "--rust-borrow-type", "Estuary.Session"]);
    let stage = r#"
graphics {
    @group(0) @binding(200) var<storage,read_write> stageOut:Array<Vec4<f32>,2>;
    @group(0) @binding(201) storage stageIn:Array<Vec4<f32>,2>;
    @compute @workgroup_size(1,1,1)
    fn prepare_screen(@builtin(global_invocation_id) invocation:Vec3<u32>) {
        stageOut[invocation.x]=Vec4<f32>(2.0,2.0,0.0,1.0);
    }
    @vertex @builtin(position)
    fn prepared_screen(@builtin(vertex_index) i:u32,@builtin(instance_index) j:u32)->Vec4<f32> {
        let x=f32((i << 1u) & 2u);
        let y=f32(i & 2u);
        let scale=stageIn[j];
        return Vec4<f32>(x*scale.x-1.0,y*scale.y-1.0,scale.z,scale.w);
    }
}
"#;
    for (from, to, err) in [
        ("fn prepared_screen", "fn alternate", "expected both prepare_screen"),
        ("size(1,1,1)", "size(1,2,1)", "fixed 1D workgroup"),
        ("stageIn:Array<Vec4<f32>,2>", "stageIn:Array<Vec4<f32>,3>", "same instance array type"),
    ] {
        fs::write(&source, original.clone() + &stage.replace(from, to)).unwrap();
        reject(&args, &tmp.0.join("invalid"), err);
    }

    // A fragment variant can only depend on words from its own pass.
    let guard = r#"
graphics {
    fn when_fast_field()->Bool {return (colors[0u] & 7u)==2u;}
    @fragment @location(0)
    fn fast_field(@builtin(position) p:Vec4<f32>)->Vec4<f32> {
        return Vec4<f32>(1.0);
    }
}
"#;
    for (from, to, err) in [
        ("fn when_fast_field", "fn other_guard", "must be supplied together"),
        ("colors[0u]", "colors[colors[1u]]", "requires fixed comparisons"),
        ("Vec4<f32>(1.0)", "textureLoad(layer,Vec2<i32>(0),0)", "adds a fragment resource"),
        ("@location(0)", "@location(1)", "preserve the fragment interface"),
    ] {
        fs::write(&source, original.clone() + stage + &guard.replace(from,to)).unwrap();
        reject(&args, &tmp.0.join("invalid"), err);
    }

    let index = r#"
graphics {
    @group(0) @binding(200) var<storage,read_write> triangles:Array<u32,6>;
    @compute @workgroup_size(1,1,1)
    fn index_screen(@builtin(global_invocation_id) id:Vec3<u32>) {
        triangles[id.x+id.y*3u]=id.x;
    }
    @vertex @builtin(position)
    fn indexed_screen(@builtin(vertex_index) i:u32)->Vec4<f32> {
        return Vec4<f32>(f32((i << 1u)&2u)*2.0-1.0,f32(i&2u)*2.0-1.0,0.0,1.0);
    }
}
"#;
    let span = r#"
graphics {
    fn when_span_field(j:u32)->Bool {return (colors[2u+j] & 8u)==8u;}
    @fragment @location(0)
    fn span_field(@builtin(position) p:Vec4<f32>)->Vec4<f32> {
        return Vec4<f32>(1.0);
    }
}
"#;
    for (extra, message) in [
        (format!("{stage}{guard}{span}"), "require an indexed draw"),
        (format!("{index}{span}"), "require an indexed draw and a fast fragment"),
        (format!("{index}{guard}{span}").replace("fn when_span_field", "fn guard"), "must be supplied together"),
        (format!("{index}{guard}{span}").replace("2u+j", "colors[j]"), "one u32 instance"),
        (format!("{index}{guard}{span}").replace("2u+j", "2u*j"), "one u32 instance"),
        (format!("{index}{guard}{span}").replace("2u+j", "2u"), "one u32 instance"),
    ] {
        fs::write(&source, original.clone() + &extra).unwrap();
        reject(&args, &tmp.0.join("invalid"), message);
    }

    for (entries, message) in [
        (
            stage.replace("prepared_screen", "prepared_screen_using_corners"),
            "ambiguous shared preparation for screen",
        ),
        (
            stage.replace("prepare_screen", "prepare_unused")
                .replace("prepared_screen", "prepared_screen_using_corners"),
            "expected both prepare_corners and prepared_screen_using_corners",
        ),
        (
            stage.replace("prepare_screen", "prepare_corners")
                .replace("prepared_screen", "prepared_screen_using_corners")
                .replace("stageIn:Array<Vec4<f32>,2>", "stageIn:Array<Vec4<f32>,3>"),
            "same instance array type",
        ),
        (
            stage.replace("prepared_screen", "banked_screen")
                .replace("stageIn[j]", "Vec4<f32>(2.0,2.0,0.0,1.0)"),
            "four-vertex triangle strip",
        ),
        (
            stage.replace("prepare_screen", "index_screen")
                .replace("prepared_screen", "indexed_screen"),
            "fixed array of u32 triangle indices",
        ),
        (
            stage.replace("prepare_screen", "bake_present")
                .replace("prepared_screen", "cached_present")
                .replace("@vertex @builtin(position)", "@fragment @location(0)")
                .replace("@builtin(vertex_index) i:u32,@builtin(instance_index) j:u32",
                         "@builtin(position) p:Vec4<f32>")
                .replace("let x=f32", "let i=u32(p.x); let j=0u; let x=f32")
                .replace("stageOut[invocation.x]=Vec4<f32>(2.0,2.0,0.0,1.0)",
                         "stageOut[invocation.x]=textureLoad(layer,Vec2<i32>(0),0)"),
            "depend only on uploaded buffers",
        ),
    ] {
        fs::write(&source, original.clone() + &entries).unwrap();
        reject(&args, &tmp.0.join("invalid"), message);
    }
    if std::env::var_os("INK_TEST_NATIVE").is_none() {
        return;
    }
    fs::write(&source, original.clone() + stage).unwrap();
    let out = tmp.0.join("game");
    success(&args, &out);
    let app = json(out.join("app.json"));
    assert_eq!(app["native_typed"]["shared_records"][0], "Estuary.Session");
    assert_eq!(app["rust_borrows"]["parameters"].as_array().unwrap().len(), 4);
    let plan = json(out.join("native/src/frame.json"));
    for pass in plan["passes"].as_array().unwrap() {
        assert_eq!(pass["vertex"], "screen");
        assert_eq!(pass["prepare"]["kernel"], "prepare_screen");
        assert_eq!(pass["prepare"]["stride"], 16);
        assert_eq!(pass["prepare"]["capacity"], 2);
    }
    let code = fs::read_to_string(out.join("native/src/lib.rs")).unwrap();
    assert!(!code.contains("call_json("));
    let data = fs::read_to_string(out.join("native/inkdata/lib.rs")).unwrap();
    assert!(data.contains("pub type l_Session=InkShared<InkFields_Session>"));
    assert!(out.join("native/inkbatch0/lib.rs").is_file());
    assert!(out.join("native/src/initial-state.rs").is_file());

    fs::write(&source, original.clone() + index + guard + span).unwrap();
    let indexed = tmp.0.join("spans");
    success(&args, &indexed);
    let frame = json(indexed.join("native/src/frame.json"));
    let choice = &frame["passes"][0]["prepare"]["variant"]["span"];
    assert_eq!(choice["entry"], "span_field");
    assert_eq!(choice["test"]["word"], 2);
    assert_eq!(choice["test"]["mask"], 8);

    let shared = stage.replace("prepare_screen", "prepare_corners")
        .replace("prepared_screen", "prepared_screen_using_corners");
    let mirror = r#"
graphics {
    @vertex @builtin(position)
    fn mirror(@builtin(vertex_index) i:u32)->Vec4<f32> {
        return Vec4<f32>(f32((i << 1u)&2u)*2.0-1.0,f32(i&2u)*2.0-1.0,0.0,1.0);
    }
    @vertex @builtin(position)
    fn prepared_mirror_using_corners(@builtin(vertex_index) i:u32,@builtin(instance_index) j:u32)->Vec4<f32> {
        let s=stageIn[j];
        return Vec4<f32>(f32((i << 1u)&2u)*s.x-1.0,f32(i&2u)*s.y-1.0,s.z,s.w);
    }
}
"#;
    let views = original.replace(r#"vertex:"screen",fragment:"present""#,
                                 r#"vertex:"mirror",fragment:"present""#);
    fs::write(&source, views + &shared + mirror).unwrap();
    let out = tmp.0.join("shared");
    success(&args, &out);
    let plan = json(out.join("native/src/frame.json"));
    assert_eq!(plan["passes"][0]["prepare"]["kernel"], "prepare_corners");
    assert_eq!(plan["passes"][1]["prepare"]["kernel"], "prepare_corners");
    assert_eq!(plan["passes"][0]["prepare"]["entry"], "prepared_screen_using_corners");
    assert_eq!(plan["passes"][1]["prepare"]["entry"], "prepared_mirror_using_corners");
}

#[test]
fn native_backdrops_require_opaque_depth_clearing_strips() {
    let tmp = Temp::new("backdrop");
    let source = tmp.0.join("estuary.ink");
    for file in ["field.bin", "chime.wav"] {
        fs::copy(Path::new(ESTUARY).with_file_name(file), tmp.0.join(file)).unwrap();
    }
    let mut args = web(source.to_str().unwrap()).to_vec();
    args[7] = "native";
    args.push("--native-typed");
    let entry = r#"
graphics {
    @vertex @builtin(position)
    fn backdrop_screen(@builtin(vertex_index) c:u32,@builtin(instance_index) b:u32)->Vec4<f32> {
        return Vec4<f32>(f32(c&1u)*2.0-1.0,f32((c>>1u)&1u)*2.0-1.0,0.0,1.0);
    }
}
"#;
    let game = fs::read_to_string(ESTUARY).unwrap()
        .replace("module Estuary;", "module Estuary; import \"std:depth\" as depthPass;")
        .replace("render.Frame", "depthPass.Frame")
        .replace("passes:[fill,copy]",
            "passes:[depthPass.layer(fill,depthPass.Depth.Clear),depthPass.layer(copy,depthPass.Depth.Clear)]")
        .replace("Topology.Triangles", "Topology.TriangleStrip")
        .replace("direct(3,1)", "direct(4,1)")
        .replace("x*2.0-1.0,y*2.0-1.0", "x-1.0,y-1.0") + entry;
    for (bad, phrase) in [
        (game.replace("blend:false", "blend:true"), "opaque depth clear"),
        (game.replace("Depth.Clear", "Depth.Disabled"), "opaque depth clear"),
        (game.replace("direct(4,1)", "direct(5,1)"), "four-vertex triangle strip"),
        (game.clone() + &entry.replace("backdrop_screen", "banked_screen"), "both banked and backdrop"),
    ] {
        fs::write(&source, bad).unwrap();
        reject(&args, &tmp.0.join("invalid"), phrase);
    }
    if std::env::var_os("INK_TEST_NATIVE").is_some() {
        fs::write(&source, game).unwrap();
        let out = tmp.0.join("game");
        success(&args, &out);
        let plan = json(out.join("native/src/frame.json"));
        for pass in plan["passes"].as_array().unwrap() {
            assert_eq!(pass["quad_vertex"], "backdrop_screen");
        }
    }
}

#[test]
fn native_ordered_quads_and_storage_expansions_use_checked_bindings() {
    let tmp = Temp::new("ordered-quads");
    let source = tmp.0.join("estuary.ink");
    let original = fs::read_to_string(ESTUARY).unwrap()
        .replace("Topology.Triangles", "Topology.TriangleStrip")
        .replace("direct(3,1)", "direct(4,1)")
        .replace("x*2.0-1.0,y*2.0-1.0", "x-1.0,y-1.0")
        .replace("let word=colors[index];",
                 "let word=colors[index+select(0u,4096u,arrayLength(&colors)==8192u)];");
    for file in ["field.bin", "chime.wav"] {
        fs::copy(Path::new(ESTUARY).with_file_name(file), tmp.0.join(file)).unwrap();
    }
    let mut args = web(source.to_str().unwrap()).to_vec();
    args[7] = "native";
    args.push("--native-typed");
    let graphics = r#"
graphics {
    @group(0) @binding(204) var<storage,read_write> expanded:Array<u32,8192>;
    @compute @workgroup_size(64,1,1)
    fn expand_colors(@builtin(global_invocation_id) id:Vec3<u32>) {
        expanded[id.x]=colors[id.x%4096u];
    }
    @group(0) @binding(200) var<storage,read_write> stageOut:Array<Vec4<f32>,32>;
    @group(0) @binding(201) storage stageIn:Array<Vec4<f32>,32>;
    @group(0) @binding(207) var<storage,read_write> visible_screen:Array<atomic<u32>,1>;
    @compute @workgroup_size(1,1,1)
    fn prepare_screen(@builtin(global_invocation_id) id:Vec3<u32>) {
        atomicOr(&visible_screen[0],1u<<id.x);
        stageOut[id.x]=Vec4<f32>(2.0,2.0,0.0,1.0);
    }
    fn screenQuad(c:u32)->Vec4<f32> {
        return Vec4<f32>(f32(c&1u)*2.0-1.0,f32((c>>1u)&1u)*2.0-1.0,0.0,1.0);
    }
    @vertex @builtin(position)
    fn banked_screen(@builtin(vertex_index) c:u32,@builtin(instance_index) b:u32)->Vec4<f32> {
        return screenQuad(c);
    }
    fn prepared(c:u32,j:u32)->Vec4<f32> {
        let scale=stageIn[j];
        return Vec4<f32>(f32(c&1u)*scale.x-1.0,f32((c>>1u)&1u)*scale.y-1.0,scale.z,scale.w);
    }
    @vertex @builtin(position)
    fn prepared_screen(@builtin(vertex_index) c:u32,@builtin(instance_index) j:u32)->Vec4<f32> {
        return prepared(c,j);
    }
    @vertex @builtin(position)
    fn banked_prepared_screen(@builtin(vertex_index) c:u32,@builtin(instance_index) b:u32)->Vec4<f32> {
        return prepared(c&3u,(b<<14u)+(c>>2u));
    }
}
"#;
    for (from, to, err) in [
        ("expand_colors", "expand_absent", "must name a read-only storage array"),
        ("64,1,1", "64,2,1", "bounded 1D dispatch"),
        ("atomic<u32>,1", "atomic<u32>,2", "one atomic u32 per 32 instances"),
        ("colors[id.x%4096u]", "id.x", "must read the array it expands"),
    ] {
        fs::write(&source, original.clone() + &graphics.replace(from, to)).unwrap();
        reject(&args, &tmp.0.join("invalid"), err);
    }
    if std::env::var_os("INK_TEST_NATIVE").is_none() {
        return;
    }
    fs::write(&source, original + graphics).unwrap();
    let out = tmp.0.join("game");
    success(&args, &out);
    let plan = json(out.join("native/src/frame.json"));
    assert_eq!(plan["retention"]["cuts"], serde_json::json!([1]));
    assert_eq!(plan["retention"]["inputs"], serde_json::json!([["words", 0]]));
    assert_eq!(plan["expansions"][0]["source"], "words");
    assert_eq!(plan["expansions"][0]["capacity"], 8192);
    assert_eq!(plan["expansions"][0]["inputs"], serde_json::json!([[0, "words"]]));
    for pass in plan["passes"].as_array().unwrap() {
        assert_eq!(pass["prepare"]["visibility"], 207);
        assert_eq!(pass["prepare"]["entry"], "banked_prepared_screen");
    }
}

#[test]
fn integer_targets_preserve_clear_words_and_check_both_sides_of_the_pass() {
    let tmp = Temp::new("word-target");
    let source = "examples/graphics/words.ink";
    let out = tmp.0.join("target");
    success(&["build-render", source, "frame"], &out);
    let frame = json(out.join("frame.json"));
    assert_eq!(frame["textures"][0]["format"], "R32Uint");
    assert_eq!(frame["passes"][0]["attachments"][0]["rgba"], 0x98badcfeu32);
    assert_eq!(frame["passes"][1]["bindings"][0]["resource"], "UintTexture");

    let gl = tmp.0.join("gl");
    success(&["emit-shader", source, "--target", "webgl2"], &gl);
    let stages = json(gl.join("shader-webgl2.json"));
    let code = stages["stages"]["verifyWord"]["source"].as_str().unwrap();
    assert!(code.contains("usampler2D") && code.contains("texelFetch"));

    let ok = fs::read_to_string(source).unwrap();
    for (old, new, reason) in [
        ("Rgba8Unorm", "Rgba16Float", "packed output requires RGBA8"),
        ("Resource.FloatTexture", "Resource.Uniform", "compatible render binding"),
        (r#"clear("surface",255)"#, r#"clear("labels",255)"#, "inconsistent render output"),
        (r#"clear("labels",0xfedcba98)"#, r#"clear("surface",0)"#, "inconsistent render output"),
        ("blend:false", "blend:true", "unblended pass"),
        (r#"clear("labels",0xfedcba98)"#, r#"clear_with("labels","tint")"#, "constant clear word"),
    ] {
        let bad = tmp.0.join("invalid.ink");
        fs::write(&bad, ok.replacen(old, new, 1)).unwrap();
        reject(&["build-render", bad.to_str().unwrap(), "frame"], &tmp.0.join("rejected"), reason);
    }
    let reader = tmp.0.join("reader.ink");
    fs::write(&reader, ok.replace("Texture2D<u32>", "Texture2D<f32>")
        .replace("if value!=expected", "if value!=f32(expected)")).unwrap();
    reject(&["build-render", reader.to_str().unwrap(), "frame"],
        &tmp.0.join("bad-reader"), "compatible render binding");
}

#[test]
fn native_unorm_graphics_calls_also_lower_to_webgl2() {
    let tmp = Temp::new("unorm");
    let file = tmp.0.join("lanes.ink");
    let source = file.to_str().unwrap();
    for (case, input, value) in [
        ("no-words", "", "p"),
        ("with-words", "@group(0) @binding(0) storage data:Array<u32>;",
         "unpack4x8unorm(data[u32(p.x)])"),
    ] {
        fs::write(&file, format!(r#"
module Lanes;
graphics {{
    {input}
    @vertex @builtin(position)
    fn point()->Vec4<f32> {{return Vec4<f32>(0.0,0.0,0.0,1.0);}}
    @fragment @location(0)
    fn color(@builtin(position) p:Vec4<f32>)->Vec4<f32> {{
        return unpack4x8unorm(pack4x8unorm({value}));
    }}
}}
"#)).unwrap();
        let gl = tmp.0.join(format!("{case}-gl"));
        success(&["emit-shader", source, "--target", "webgl2"], &gl);
        let doc = json(gl.join("shader-webgl2.json"));
        let stage = doc["stages"]["color"]["source"].as_str().unwrap();
        assert!(stage.contains("255.0"));
        assert!(!stage.contains("packUnorm4x8"));
        let gpu = tmp.0.join(format!("{case}-wgsl"));
        success(&["emit-shader", source, "--target", "wgsl"], &gpu);
        let raw = fs::read_to_string(gpu.join("shader.wgsl")).unwrap();
        assert!(raw.contains("unpack4x8unorm(pack4x8unorm("));
    }
}
