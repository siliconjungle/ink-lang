use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use verified_language::{
    development::{
        self,
        live::{Live, Overlays},
    },
    modules::{self, Incremental, ModuleLimits, Sources},
};

fn dir(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("build/dev-{name}"));
    fs::create_dir_all(&d).unwrap();
    d.canonicalize().unwrap()
}
fn cli(args: &[&str]) -> (bool, Value) {
    let result = Command::new(env!("CARGO_BIN_EXE_ink"))
        .args(args)
        .output()
        .unwrap();
    (
        result.status.success(),
        serde_json::from_slice(&result.stdout).unwrap_or_else(|e| {
            panic!("{args:?}: {e}: {}", String::from_utf8_lossy(&result.stderr))
        }),
    )
}

#[test]
fn reuse_never_skips_permissions_limits_or_dependent_typing() {
    use std::cell::Cell;
    struct Files {
        allow: Cell<bool>,
    }
    impl Sources for Files {
        fn resolve(&self, _: Option<&Path>, p: &Path) -> Result<PathBuf, String> {
            Ok(p.to_owned())
        }
        fn read(&self, p: &Path, _: usize) -> Result<String, String> {
            Ok(if p == Path::new("a.ink") {
                r#"module A; import "b.ink" as b; fn f()->u32{return b.answer();}"#
            } else {
                "module B; fn answer()->u32{return 17;}"
            }
            .into())
        }
        fn allow(&self, _: &Path, _: &Path, _: &str) -> bool {
            self.allow.get()
        }
    }
    let files = Files {
        allow: Cell::new(true),
    };
    let mut session = Incremental::default();
    let limits = ModuleLimits::DEVELOPMENT;
    let before = session.read("a.ink", &files, limits).unwrap();
    assert_eq!(session.stats().parsed, 2);
    let warm = session.read("a.ink", &files, limits).unwrap();
    assert_eq!(session.stats().reused_syntax, 2);
    assert_eq!(
        serde_json::to_value(before.program).unwrap(),
        serde_json::to_value(warm.program).unwrap()
    );
    files.allow.set(false);
    assert!(session.read("a.ink", &files, limits).is_err());
    files.allow.set(true);
    assert!(session
        .read(
            "a.ink",
            &files,
            ModuleLimits {
                tokens: 1,
                ..limits
            }
        )
        .is_err());
    assert!(session
        .read("a.ink", &files, ModuleLimits { files: 1, ..limits })
        .is_err());
    assert!(session.read("a.ink", &files, limits).is_ok());
}

#[test]
fn unsaved_import_reloads_and_invalid_edits_preserve_working_revision() {
    let root = dir("reload");
    let file = root.join("a.ink");
    let other = root.join("b.ink");
    let mut overlay = Overlays::default();
    overlay.documents.insert(
        file.clone(),
        r#"module A; import "b.ink" as b; fn f()->u32{return b.answer();}"#.into(),
    );
    let mut live = Live::default();
    for (i, value) in [10, 20].into_iter().enumerate() {
        overlay.documents.insert(
            other.clone(),
            format!("module B; fn answer()->u32{{return {value};}}"),
        );
        live.reload(&file, &overlay, false).unwrap();
        assert_eq!(live.stats().parsed, 2 - i);
        assert_eq!(live.stats().reused_syntax, i);
        assert_eq!(live.call("f", json!([])).unwrap()["value"], value);
    }
    overlay.documents.insert(
        other.clone(),
        "module B; fn answer()->Bool{return true;}".into(),
    );
    assert!(live.reload(&file, &overlay, false).is_err());
    assert_eq!(live.call("f", json!([])).unwrap()["value"], 20);
}

#[test]
fn replay_divergence_fails_atomically_and_allows_explicit_reset() {
    let path = dir("replay").join("counter.ink");
    let mut files = Overlays::default();
    let source = include_str!("../examples/packages/counter/lib.ink");
    files.documents.insert(path.clone(), source.into());
    let mut live = Live::default();
    live.reload(&path, &files, false).unwrap();
    let call = |live: &mut Live| live.call("add", json!([4])).unwrap()["result"]["value"].clone();
    assert_eq!(call(&mut live), 4);
    assert_eq!(call(&mut live), 8);
    live.rewind(1).unwrap();
    assert_eq!(live.history_len(), 1);
    files
        .documents
        .insert(path.clone(), source.replace("100", "3"));
    assert!(live
        .reload(&path, &files, false)
        .unwrap_err()
        .contains("diverged at call 0"));
    assert_eq!(call(&mut live), 8);
    live.reload(&path, &files, true).unwrap();
    assert_eq!(call(&mut live), 3);
}

#[test]
fn check_json_uses_original_module_and_position() {
    let root = dir("diagnostics");
    fs::write(
        root.join("bad.ink"),
        "module Bad;\n// λ\nfn answer()->u32{return false;}",
    )
    .unwrap();
    let file = root.join("root.ink");
    fs::write(
        &file,
        r#"module Root; import "bad.ink" as b; fn run()->u32{return b.answer();}"#,
    )
    .unwrap();
    let (ok, result) = cli(&["check", file.to_str().unwrap(), "--json"]);
    assert!(!ok);
    let d = &result["diagnostics"][0];
    assert_eq!(d["path"], json!(root.join("bad.ink")));
    assert_eq!(d["line"], 3);
    assert_eq!(d["column"], 1);
    let other = development::diagnostic("std:words:12:8: example: further detail", None);
    assert_eq!(other["path"], "std:words");
    assert_eq!(other["message"], "example: further detail");
}

#[test]
fn search_indexes_are_complete_and_respect_package_exports() {
    let all = development::index::reference("");
    for (id, _) in modules::STANDARD {
        assert!(
            all["standard"]
                .as_array()
                .unwrap()
                .iter()
                .any(|s| s["path"] == *id),
            "{id}"
        );
    }
    let (_, filtered) = cli(&["reference", "weighted_v1"]);
    assert!(filtered["standard"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["name"] == "weighted_v1"));
    let (_, private) = cli(&["reference", "cap", "--package", "examples/packages/counter"]);
    assert_eq!(private["exports"], json!([]));
    let (_, api) = cli(&[
        "reference",
        "clamp",
        "--package",
        "examples/packages/counter",
    ]);
    assert_eq!(
        api["exports"][0]["export"]["id"],
        "ink:sample.counter/v1/clamp"
    );
    let (_, examples) = cli(&["examples", "weighted_v1"]);
    assert!(examples["examples"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["path"] == "examples/generation.ink"));
}

#[test]
fn test_discovery_ignores_non_tests_and_fails_on_a_false_test() {
    let root = dir("tests");
    fs::write(
        root.join("foo.test.ink"),
        "module T;fn test_a()->Bool{return true;}fn test_b()->Bool{return false;}",
    )
    .unwrap();
    fs::write(root.join("other.ink"), "not a program").unwrap();
    let (ok, result) = cli(&["test", root.to_str().unwrap(), "--list"]);
    assert!(ok);
    assert_eq!(result["tests"].as_array().unwrap().len(), 2);
    let (ok, result) = cli(&["test", root.to_str().unwrap()]);
    assert!(!ok);
    assert_eq!(result["failures"], 1);
    assert_eq!(result["tests"][1]["name"], "test_b");
}

#[test]
fn target_report_distinguishes_fallback_from_device_eligibility() {
    let (ok, v) = cli(&["targets", "examples/generation.ink"]);
    assert!(ok);
    for name in ["rust", "javascript", "wasm32"] {
        assert_eq!(v[name]["supported"], true);
    }
    let f = v["gpu"]["functions"].as_array().unwrap();
    assert!(f
        .iter()
        .any(|entry| entry["name"] == "word" && entry["gpu"] == true));
    assert!(f
        .iter()
        .any(|entry| entry["name"] == "stream" && entry["fallback_reason"].is_string()));
}
fn protocol(requests: Vec<Value>) -> Vec<Value> {
    let mut process = Command::new(env!("CARGO_BIN_EXE_ink"))
        .args(["lsp", "--stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut bytes = vec![];
    for mut msg in requests {
        msg["jsonrpc"] = json!("2.0");
        let frame = msg.to_string();
        write!(bytes, "Content-Length: {}\r\n\r\n{}", frame.len(), frame).unwrap();
    }
    process.stdin.take().unwrap().write_all(&bytes).unwrap();
    let output = process.wait_with_output().unwrap();
    assert!(output.status.success());
    let mut data = std::str::from_utf8(&output.stdout).unwrap();
    let mut results = vec![];
    while !data.is_empty() {
        let (header, body) = data.split_once("\r\n\r\n").unwrap();
        let length = header
            .strip_prefix("Content-Length: ")
            .unwrap()
            .parse::<usize>()
            .unwrap();
        let (json, tail) = body.split_at(length);
        data = tail;
        results.push(serde_json::from_str(json).unwrap());
    }
    results
}
#[test]
fn lsp_diagnostics_edits_alias_completion_hover_and_locations() {
    let folder = dir("lsp with spaces");
    let as_uri = |p: &Path| format!("file://{}", p.to_string_lossy().replace(' ', "%20"));
    let root = as_uri(&folder);
    let source = as_uri(&folder.join("main.ink"));
    let lib = as_uri(&folder.join("lib.ink"));
    fs::write(
        folder.join("lib.ink"),
        "module Lib;\nfn answer()->u32{return false;}",
    )
    .unwrap();
    let text="module Main;\nimport \"lib.ink\" as lib;\nimport \"std:random\" as rng;\nfn f()->u32{return lib.answer();}\nfn g()->u32{return rng.word_v1(5,9);}";
    let open = |uri: &str, text: &str| {
        json!({"method":"textDocument/didOpen","params":{"textDocument":{
        "uri":uri,"version":1,"text":text,"languageId":"ink"}}})
    };
    let feature = |id: u64, name: &str, line: u64, column: u64| {
        json!({"id":id,"method":format!("textDocument/{name}"),
        "params":{"textDocument":{"uri":source},"position":{"line":line,"character":column}}})
    };
    let replies = protocol(vec![
        json!({"id":1,"method":"initialize","params":{"rootUri":root}}),
        open(&source, text),
        open(&lib, "module Lib;\nfn answer()->u32{return 7;}"),
        feature(2, "completion", 4, 23),
        feature(3, "hover", 3, 25),
        feature(4, "definition", 3, 25),
        json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":lib,"version":2},
            "contentChanges":[{"range":{"start":{"line":1,"character":24},"end":{"line":1,"character":25}},"text":"false"}]}}),
        json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":lib,"version":3},
            "contentChanges":[{"text":"module Lib;\nfn answer()->u32{return 9;}"}]}}),
        json!({"id":5,"method":"shutdown","params":null}),
        json!({"method":"exit"}),
    ]);
    let result = |id: u64| replies.iter().find(|v| v["id"] == id).unwrap()["result"].clone();
    assert_eq!(result(1)["capabilities"]["positionEncoding"], "utf-16");
    assert!(result(2)["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["label"] == "weighted_v1"));
    assert!(result(3)["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("answer()->u32"));
    assert_eq!(result(4)["uri"], lib);
    assert_eq!(result(4)["range"]["start"], json!({"line":1,"character":3}));
    let sets = replies
        .iter()
        .filter(|r| r["params"]["uri"] == lib)
        .map(|r| r["params"]["diagnostics"].as_array().unwrap().len())
        .collect::<Vec<_>>();
    assert_eq!(sets, vec![1, 0, 1, 0]);
}

#[test]
fn real_maps_resolve_imported_javascript_rust_gpu_and_wasm_when_enabled() {
    use verified_language::{core::CheckedModule, development::maps::Maps};
    let source = "examples/generation.ink";
    let output = dir("maps");
    let build = |target: &str, path: &Path| {
        let out = Command::new(env!("CARGO_BIN_EXE_ink"))
            .args(["build", source, "--source-map", "--target", target, "-o"])
            .arg(path)
            .env("CARGO_NET_OFFLINE", "true")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    let map = |path: &Path| {
        let map: Value =
            serde_json::from_slice(&fs::read(format!("{}.map", path.display())).unwrap()).unwrap();
        assert_eq!(map["version"], 3);
        assert!(map["mappings"].as_str().is_some_and(|s| !s.is_empty()));
        let names = map["names"].as_array().unwrap();
        for entry in map["x_ink"]["entries"].as_array().unwrap() {
            let source = entry["source"].as_u64().unwrap() as usize;
            let text = map["sourcesContent"][source].as_str().unwrap();
            let row = entry["original"][0].as_u64().unwrap() as usize;
            let column = entry["original"][1].as_u64().unwrap() as usize;
            let mut line = text.lines().nth(row).unwrap().encode_utf16();
            let rest = String::from_utf16(&line.by_ref().skip(column).collect::<Vec<_>>()).unwrap();
            let name = names[entry["name"].as_u64().unwrap() as usize]
                .as_str()
                .unwrap()
                .rsplit('.')
                .next()
                .unwrap();
            assert!(rest.starts_with(name), "{rest:?} {name:?}");
        }
        map
    };
    let js = output.join("program.mjs");
    build("javascript", &js);
    let js_map = map(&js);
    assert!(js_map["names"]
        .as_array()
        .unwrap()
        .contains(&json!("ink.std.random.word_v1")));
    let rust = output.join("rust");
    build("rust", &rust);
    let rust_map = map(&rust.join("src/lib.rs"));
    assert_eq!(rust_map["sourcesContent"], js_map["sourcesContent"]);
    let gpu = output.join("gpu");
    let loaded = modules::load(source).unwrap();
    let module = CheckedModule::from_source(loaded.program).unwrap();
    verified_language::runtime::emit_gpu(module.program(), &gpu).unwrap();
    Maps::new(&loaded.files, &module)
        .unwrap()
        .gpu(&gpu)
        .unwrap();
    let shaders = fs::read_dir(gpu.join("gpu/f2"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "wgsl"))
        .collect::<Vec<_>>();
    assert!(!shaders.is_empty());
    for shader in shaders {
        assert_eq!(map(&shader)["names"], json!(["generation_examples.space"]));
    }
    if std::env::var_os("INK_TEST_WASM").is_some() {
        let wasm = output.join("compiled.wasm");
        build("wasm32", &wasm);
        let m = map(&wasm);
        let size = fs::metadata(&wasm).unwrap().len();
        assert!(m["names"]
            .as_array()
            .unwrap()
            .contains(&json!("generation_examples.space")));
        assert!(m["x_ink"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["generated"][0] == 0 && e["generated"][1].as_u64().unwrap() < size));
    }
}
