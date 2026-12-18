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
fn commands_events_and_replay_match_the_independent_model() {
    let tmp = Temp::new("web");
    for (source, name) in [(SOURCE, "swatch"), (FIELD, "field")] {
        let out = tmp.0.join(name);
        success(&web(source), &out);
        let receipt = json(out.join("app.json"));
        assert_eq!(receipt["web_cpu"], "javascript");
        assert_eq!(receipt["web_transfer"], "json");
        assert_eq!(receipt["timed"], source == SOURCE);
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
    let args = ["emit-shader", file.to_str().unwrap()];
    reject(&args, &out, "unknown graphics member");
    fs::write(file.clone(), src).unwrap();
    success(&args, &out);
    let desc = json(out.join("shader.json"));
    assert_eq!(desc["origins"].as_array().unwrap().len(), 2);
}
