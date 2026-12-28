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

// Multiple debug and release test processes can edit the same named fixture.
// Retain only explicitly requested map outputs for the external map verifier.
struct TestDir(PathBuf);
impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn dir(name: &str) -> PathBuf {
    thread_local! {
        static OWNED: std::cell::RefCell<Vec<TestDir>> = const {std::cell::RefCell::new(Vec::new())};
    }
    let build = Path::new(env!("CARGO_MANIFEST_DIR")).join("build");
    fs::create_dir_all(&build).unwrap();
    if name == "maps" && std::env::var("INK_KEEP_TEST_MAPS").as_deref() == Ok("1") {
        let d = build.join("dev-maps");
        fs::create_dir_all(&d).unwrap();
        return d.canonicalize().unwrap();
    }
    for i in 0..1024 {
        let d = build.join(format!("dev-{name}-{}-{i}", std::process::id()));
        match fs::create_dir(&d) {
            Ok(()) => {
                OWNED.with(|dirs| dirs.borrow_mut().push(TestDir(d.clone())));
                return d.canonicalize().unwrap();
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("cannot create fixture directory {e}"),
        }
    }
    panic!("test directory collision")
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
    let (mut editable, sealed) = session.read_checked("a.ink", &files, limits).unwrap();
    assert_eq!(session.stats().inferred_bodies, 2);
    editable.program.functions.clear();
    let (_, second) = session.read_checked("a.ink", &files, limits).unwrap();
    assert_eq!(session.stats().reused_bodies, 2);
    assert_eq!(session.stats().inferred_bodies, 0);
    assert_eq!(sealed.bytes().unwrap(), second.bytes().unwrap());
    files.allow.set(false);
    assert!(session.read_checked("a.ink", &files, limits).is_err());
    assert!(session.read("a.ink", &files, limits).is_err());
    files.allow.set(true);
    assert!(session
        .read_checked("a.ink", &files, ModuleLimits { files: 1, ..limits })
        .is_err());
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
        assert_eq!(live.stats().reused_bodies, i);
        assert_eq!(live.stats().inferred_bodies, 2 - i);
        assert_eq!(live.call("f", json!([])).unwrap()["value"], value);
    }
    overlay.documents.insert(
        other.clone(),
        "module B; fn answer()->Bool{return true;}".into(),
    );
    assert!(live.reload(&file, &overlay, false).is_err());
    assert_eq!(live.call("f", json!([])).unwrap()["value"], 20);
    // A failed edit cannot supply any new cached admission.
    overlay.documents.insert(
        other.clone(),
        "module B; fn answer()->u32{return 20;}".into(),
    );
    live.reload(&file, &overlay, false).unwrap();
    assert_eq!(live.stats().reused_bodies, 2);
    overlay.documents.insert(
        file.clone(),
        r#"module A; import "b.ink" as b; fn f()->Bool{return b.answer();}"#.into(),
    );
    overlay
        .documents
        .insert(other, "module B; fn answer()->Bool{return true;}".into());
    live.reload(&file, &overlay, false).unwrap();
    assert_eq!(live.stats().reused_bodies, 0);
    assert_eq!(live.call("f", json!([])).unwrap()["value"], true);
    assert_eq!(live.history_len(), 0);
    live.rewind(0).unwrap();
    assert!(live.rewind(1).is_err());
    assert_eq!(
        live.call("unknown", json!([])).unwrap_err(),
        "unknown action unknown"
    );
}

#[test]
fn edited_loops_recheck_only_the_dependent_bodies_and_match_a_clean_build() {
    let root = dir("loop-edit");
    let path = root.join("root.ink");
    let mut files = Overlays::default();
    files.documents.insert(
        path.clone(),
        r#"module Root;
        import "a.ink" as a; import "b.ink" as b;
        fn total(xs:List<u32>)->u32{return a.sum(xs)+b.sum(xs);}"#
            .into(),
    );
    let library = |name: &str, scale: u32| {
        format!("module {name}; fn transform(x:u32)->u32{{return x*{scale};}}
            fn sum(xs:List<u32>)->u32{{var total:u32=0; for x in xs {{total=total+transform(x);}} return total;}}")
    };
    files.documents.insert(root.join("b.ink"), library("B", 2));
    let mut session = Live::default();
    for scale in 1..=8 {
        files
            .documents
            .insert(root.join("a.ink"), library("A", scale));
        let id = session.reload(&path, &files, false).unwrap();
        let clean = Live::default().reload(&path, &files, false).unwrap();
        assert_eq!(id["identity"], clean["identity"]);
        assert_eq!(
            session.stats().reused_bodies,
            if scale == 1 { 0 } else { 3 }
        );
        assert_eq!(
            session.call("total", json!([[1, 4]])).unwrap()["value"],
            5 * (scale + 2)
        );
    }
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
fn check_reports_imported_executable_limits_at_the_declaration() {
    let root = dir("body-limit");
    let helper = root.join("helper.ink");
    let file = root.join("root.ink");
    fs::write(
        &file,
        r#"module Root; import "helper.ink" as h; fn run()->u32{return h.total()+h.more();}"#,
    ).unwrap();
    // The command runs on the compiler's stack, where the bounds are larger.
    let edges = verified_language::core::MAX_EXPRESSION_DEPTH * verified_language::nesting::DEEP;
    let sum = vec!["1"; edges + 2].join("+");
    fs::write(&helper, format!(
        "module Helper;\n// test\nfn total()->u32{{return {sum};}}\nfn more()->u32{{return {sum};}}"
    )).unwrap();
    let (ok, result) = cli(&["check", file.to_str().unwrap(), "--json"]);
    assert!(!ok);
    let d = &result["diagnostics"][0];
    assert_eq!(d["path"], json!(helper));
    assert_eq!(d["line"], 3);
    assert_eq!(d["column"], 1);
    let message = d["message"].as_str().unwrap();
    assert!(message.contains("nesting limit exceeded in function Helper.total"), "{d}");
    assert!(d["details"].as_str().unwrap().contains("in function Helper.more"), "{d}");
    let plain = Command::new(env!("CARGO_BIN_EXE_ink")).arg("check").arg(&file).output().unwrap();
    assert!(!plain.status.success());
    let err = String::from_utf8_lossy(&plain.stderr);
    assert!(err.contains("helper.ink:3:1") && err.contains("Helper.total"), "{err}");
    assert!(err.contains("in function Helper.more"), "{err}");
    assert!(!err.contains("ink_m"));
    fs::remove_dir_all(root).unwrap();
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
    assert_eq!(d["column"], 25);
    assert_eq!(d["end_line"], 3);
    assert_eq!(d["end_column"], 30);
    let other = development::diagnostic("std:words:12:8: example: further detail", None);
    assert_eq!(other["path"], "std:words");
    assert_eq!(other["message"], "example: further detail");
    let other = development::diagnostic("std:words:12:8-13:9: example: extra detail", None);
    assert_eq!(other["path"], "std:words");
    assert_eq!(other["end_line"], 13);
    assert_eq!(other["end_column"], 9);
    assert_eq!(other["message"], "example: extra detail");
}

#[test]
fn new_package_works_offline_and_never_reuses_the_destination() {
    let root = dir("starter");
    let run = |cwd: &Path, args: &[&str], ok: bool| {
        let r = Command::new(env!("CARGO_BIN_EXE_ink"))
            .current_dir(cwd)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            r.status.success(),
            ok,
            "{args:?}: {}",
            String::from_utf8_lossy(&r.stderr)
        );
        String::from_utf8(r.stdout).unwrap()
    };
    let guide = run(&root, &["guide"], true);
    assert_eq!(guide, include_str!("../docs/writing-ink.md"));
    let section = run(&root, &["guide", "GENERICS"], true);
    assert!(section.starts_with("## Buffer"));
    assert!(section.contains("twice<u32>(values)") && !section.contains("module Inventory;"));
    run(
        &root,
        &["guide", "no-matching-section-in-this-guide"],
        false,
    );
    for name in [
        "../escape",
        "demo..palette",
        "demo.Bad",
        "0bad",
        "demo palette",
    ] {
        run(&root, &["new", name, "-o", "untouched"], false);
        assert!(!root.join("untouched").exists());
    }
    let new = ["new", "demo.palette"];
    let created: Value = serde_json::from_str(&run(&root, &new, true)).unwrap();
    assert_eq!(created["directory"], "demo.palette");
    let project = root.join("demo.palette");
    assert_eq!(
        created["files"].as_array().unwrap().len(),
        fs::read_dir(&project).unwrap().count()
    );
    assert!(!project.join("policy.json").exists());
    let report: Value = serde_json::from_str(&run(&project, &["test", "."], true)).unwrap();
    assert_eq!(report["tests"].as_array().unwrap().len(), 3);
    assert_eq!(
        run(
            &project,
            &["run", "lib.ink", "shade", "arguments.json"],
            true
        )
        .trim(),
        "0"
    );
    run(&project, &["package", "api", ".", "-o", "first.inki"], true);
    run(
        &project,
        &["package", "pack", ".", "-o", "first.inkpkg"],
        true,
    );
    let archive = verified_language::packages::open(&project.join("first.inkpkg"), None).unwrap();
    assert_eq!(archive.root.manifest.exports, ["shade"]);
    assert_eq!(archive.root.sources.keys().collect::<Vec<_>>(), ["lib.ink"]);
    assert!(archive.lock.packages.is_empty());
    let (loaded, _) = archive.compile(ModuleLimits::RESTRICTED).unwrap();
    assert!(loaded.package_exports.unwrap().contains("shade"));
    let original = project.join("lib.ink");
    fs::write(&original, "working draft").unwrap();
    run(&root, &new, false);
    assert_eq!(fs::read_to_string(&original).unwrap(), "working draft");
    run(
        &root,
        &["new", "demo.other", "-o", "a fresh directory"],
        true,
    );
    assert!(root.join("a fresh directory/ink.lock").is_file());
    let empty = root.join("empty");
    fs::create_dir(&empty).unwrap();
    run(&root, &["new", "demo.other", "-o", "empty"], false);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&empty, root.join("link")).unwrap();
        run(&root, &["new", "demo.other", "-o", "link"], false);
    }
    assert_eq!(fs::read_dir(&empty).unwrap().count(), 0);
}

#[test]
fn reserved_function_error_underlines_the_declaration_not_a_call() {
    let root = dir("reserved");
    let file = root.join("root.ink");
    fs::write(&file, "module Root;\nfn example()->u32{return choose(true,1,0);}\nfn choose(n:u32)->u32{return n;}").unwrap();
    let (ok, result) = cli(&["check", file.to_str().unwrap(), "--json"]);
    assert!(!ok);
    let d = &result["diagnostics"][0];
    assert_eq!(d["path"], json!(file));
    assert_eq!(d["line"], 3);
    assert_eq!(d["column"], 4);
    assert_eq!(d["end_line"], 3);
    assert_eq!(d["end_column"], 10);
    assert!(d["message"]
        .as_str()
        .unwrap()
        .contains("reserved function name 'choose'"));
}

#[test]
fn writing_guide_examples_are_independent_test_programs() {
    let root = dir("writing");
    let guide = include_str!("../docs/writing-ink.md").replace("\r\n", "\n");
    let mut examples = 0;
    for block in guide.split("~~~ink\n").skip(1) {
        let (source, _) = block.split_once("\n~~~").expect("unclosed Ink example");
        assert!(source.starts_with("module ") && source.contains("fn test_"));
        examples += 1;
        fs::write(root.join(format!("sample{examples}.test.ink")), source).unwrap();
    }
    assert!(examples >= 12);
    let (ok, report) = cli(&["test", root.to_str().unwrap()]);
    assert!(ok, "{report}");
    assert_eq!(report["files"], examples);
    assert!(report["tests"].as_array().unwrap().len() >= examples);
    assert_eq!(report["failures"], 0);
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
    assert!(all["syntax"][0].as_str().unwrap().contains("Writing Ink"));
    assert!(all["standard"]
        .as_array()
        .unwrap()
        .iter()
        .all(|item| !item["documentation"].as_str().unwrap().is_empty()));
    let (_, choice) = cli(&["reference", "CHOOSE"]);
    assert_eq!(choice["reserved_functions"], json!(["choose"]));
    let (_, fallback) = cli(&["reference", "unwrap_or"]);
    assert_eq!(fallback["reserved_functions"], json!([]));
    assert!(fallback["methods"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["name"] == "unwrap_or" && e["action_only"] == true));
    assert!(fallback["syntax"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s.as_str().unwrap().contains("match value")));
    let (_, filtered) = cli(&["reference", "weighted_v1"]);
    assert!(filtered["standard"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["name"] == "weighted_v1"
            && s["documentation"].as_str().unwrap().contains("zero-based")));
    let (_, by_description) = cli(&["reference", "Zero weights never win"]);
    assert_eq!(by_description["standard"][0]["name"], "weighted_v1");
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
fn multiline_import_locations_preserve_original_spelling_and_scalar_columns() {
    let root = dir("semantic-spans");
    fs::write(
        root.join("base.ink"),
        "module Base; fn flag(x:u32)->Bool{return x>0;}",
    )
    .unwrap();
    let file = root.join("source.ink");
    fs::write(
        &file,
        "module Root; import \"consumer.ink\" as c; fn run()->u32{return c.answer();}",
    )
    .unwrap();
    let consumer = root.join("consumer.ink");
    let header = "module Consumer;\r\nimport \"base.ink\" as b;\r\n";
    let prefix = "fn answer()->u32{let ok=b.flag(1);return ";
    fs::write(
        &consumer,
        format!("{header}{prefix}b.flag(\r\n    2\r\n  );}}"),
    )
    .unwrap();
    let (ok, result) = cli(&["check", file.to_str().unwrap(), "--json"]);
    assert!(!ok);
    let d = &result["diagnostics"][0];
    assert_eq!(d["path"], json!(consumer));
    assert_eq!(d["line"], 3, "{d}");
    assert_eq!(d["column"], prefix.chars().count() + 1);
    assert_eq!(d["end_line"], 5);
    assert_eq!(d["end_column"], 4);
    assert!(!d["details"].as_str().unwrap().contains("ink_m"));
    let prefix = "fn answer()->u32{let title=\"🚀界\";let other=false;return ";
    fs::write(&consumer, format!("{header}{prefix}false;}}")).unwrap();
    let (ok, result) = cli(&["check", file.to_str().unwrap(), "--json"]);
    assert!(!ok);
    let d = &result["diagnostics"][0];
    assert_eq!(d["column"], prefix.chars().count() + 1, "{d}");
    assert_eq!(d["end_column"], prefix.chars().count() + 6);
    let prefix = "change report()->u32 emits(updated){emit updated(";
    fs::write(
        &consumer,
        format!(
            "{header}fn answer()->u32{{return 1;}}\nevent updated:u32;\n{prefix}false);return 1;}}"
        ),
    )
    .unwrap();
    let (ok, result) = cli(&["check", file.to_str().unwrap(), "--json"]);
    assert!(!ok);
    let d = &result["diagnostics"][0];
    assert_eq!(d["path"], json!(consumer));
    assert_eq!(d["line"], 5, "{d}");
    assert_eq!(d["column"], prefix.chars().count() + 1);
    assert_eq!(d["end_column"], prefix.chars().count() + 6);
}

#[test]
fn lsp_selects_the_failing_occurrence_in_the_unsaved_utf16_buffer() {
    let folder = dir("lsp-utf16-spans");
    let as_uri = |p: &Path| format!("file://{}", p.to_string_lossy().replace(' ', "%20"));
    let file = folder.join("main.ink");
    fs::write(&file, "module Saved; fn f()->u32{return 5;}").unwrap();
    let prefix = "fn f()->u32{let title=\"🎨\";let valid=false;return ";
    let text = format!("module Live;\n{prefix}false;}}");
    let uri = as_uri(&file);
    let replies = protocol(vec![
        json!({"id":1,"method":"initialize","params":{"rootUri":as_uri(&folder)}}),
        json!({"method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":11,"text":text,"languageId":"ink"}}}),
        json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":12},"contentChanges":[{"text":format!("module Live;\n{prefix}42;}}")}]}}),
        json!({"id":2,"method":"shutdown","params":null}),
        json!({"method":"exit"}),
    ]);
    let diagnostics = |v| {
        replies
            .iter()
            .find(|r| r["params"]["version"] == json!(v) && r["params"]["uri"] == uri)
            .unwrap()["params"]["diagnostics"]
            .clone()
    };
    let start = prefix.encode_utf16().count();
    assert_eq!(
        diagnostics(11)[0]["range"],
        json!({"start":{"line":1,"character":start},"end":{"line":1,"character":start+5}})
    );
    assert_eq!(diagnostics(12), json!([]));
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
    let direct = |m: &Value, path: &Path| {
        assert_eq!(m["x_ink"]["granularity"], "declaration+call");
        let calls = m["x_ink"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["kind"] == "call" && e["caller"] == "stream")
            .collect::<Vec<_>>();
        assert_eq!(calls.len(), 1, "{path:?}");
        let c = calls[0];
        assert_eq!(
            m["names"][c["name"].as_u64().unwrap() as usize],
            "ink.std.random.stream_v1"
        );
        assert_eq!(
            m["sources"][c["source"].as_u64().unwrap() as usize],
            "generation.ink"
        );
        assert_eq!(c["original"], json!([5, 50]));
        assert_eq!(c["original_end"], json!([5, 59]));
        let y = c["generated"][0].as_u64().unwrap() as usize;
        let x = c["generated"][1].as_u64().unwrap() as usize;
        let end = c["generated_end"][1].as_u64().unwrap() as usize;
        assert_eq!(c["generated_end"][0], y);
        let bytes = fs::read(path).unwrap();
        if m["x_ink"]["target"] == "wasm32" {
            assert_eq!(y, 0);
            assert_eq!(bytes[x], 0x10); // call
            assert!(end > x + 1 && end <= bytes.len());
            assert!(bytes[x + 1..end - 1].iter().all(|b| *b & 128 != 0));
            assert!(bytes[end - 1] & 128 == 0);
        } else {
            let code = std::str::from_utf8(&bytes).unwrap();
            let line = code
                .lines()
                .nth(y)
                .unwrap()
                .encode_utf16()
                .collect::<Vec<_>>();
            let word = String::from_utf16(&line[x..end]).unwrap();
            assert_eq!(line[end], b'(' as u16);
            if m["x_ink"]["target"] == "rust" {
                assert_eq!(
                    word,
                    format!("function_l_{}", c["linked"].as_str().unwrap())
                );
            } else {
                let n = word.strip_prefix("__fn").unwrap().parse::<usize>().unwrap();
                let p = modules::load(source).unwrap().program;
                assert_eq!(p.functions[n].name, c["linked"]);
            }
        }
    };
    let js = output.join("program.mjs");
    build("javascript", &js);
    let js_map = map(&js);
    direct(&js_map, &js);
    assert!(js_map["names"]
        .as_array()
        .unwrap()
        .contains(&json!("ink.std.random.word_v1")));
    let rust = output.join("rust");
    build("rust", &rust);
    let rust_map = map(&rust.join("src/lib.rs"));
    direct(&rust_map, &rust.join("src/lib.rs"));
    assert_eq!(rust_map["sourcesContent"], js_map["sourcesContent"]);
    let gpu = output.join("gpu");
    let loaded = modules::load(source).unwrap();
    let module = CheckedModule::from_source(loaded.program).unwrap();
    verified_language::runtime::emit_gpu(module.program(), &gpu).unwrap();
    Maps::new(&loaded.files, &module)
        .unwrap()
        .gpu(&gpu)
        .unwrap();
    direct(&map(&gpu.join("program.mjs")), &gpu.join("program.mjs"));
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
        direct(&m, &wasm);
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

#[test]
fn call_maps_disambiguate_imports_and_omit_duplicate_or_replaced_calls() {
    use verified_language::{core::CheckedModule, development::maps::Maps};
    let folder = dir("call-map");
    for (name, add) in [("A", 1), ("B", 2)] {
        fs::write(
            folder.join(format!("{name}.ink")),
            format!("module {name}; fn compute(x:u32)->u32{{return x+{add};}}"),
        )
        .unwrap();
    }
    let path = folder.join("root.ink");
    let input = r#"module Root;
import "A.ink" as a;
import "B.ink" as b;
fn both(x:u32)->u32{let desc="🖋 a.compute(7)"; /* b.compute() */ return a.compute(b.compute(x));}
fn twice(x:u32)->u32{return a.compute(a.compute(x));}"#;
    fs::write(&path, input).unwrap();
    let loaded = modules::load(&path).unwrap();
    let module = CheckedModule::from_source(loaded.program).unwrap();
    let output = folder.join("program.mjs");
    let result = Command::new(env!("CARGO_BIN_EXE_ink"))
        .arg("build")
        .arg(&path)
        .args(["--source-map", "--target", "javascript", "-o"])
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let map = || -> Value {
        serde_json::from_slice(&fs::read(folder.join("program.mjs.map")).unwrap()).unwrap()
    };
    let m = map();
    let calls = |m: &Value| {
        m["x_ink"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["kind"] == "call")
            .cloned()
            .collect::<Vec<_>>()
    };
    let entries = calls(&m);
    assert_eq!(entries.len(), 2, "{entries:?}");
    for (name, qualifier) in [("A.compute", "a.compute"), ("B.compute", "b.compute")] {
        let e = entries
            .iter()
            .find(|e| m["names"][e["name"].as_u64().unwrap() as usize] == name)
            .unwrap();
        assert_eq!(e["caller"], "both");
        let src = input.lines().nth(3).unwrap();
        let col = src[..src.rfind(qualifier).unwrap() + 2]
            .encode_utf16()
            .count();
        assert_eq!(e["original"], json!([3, col]));
        assert_eq!(e["original_end"], json!([3, col + 7]));
    }
    Maps::for_build(&loaded.files, &module, false)
        .unwrap()
        .javascript(&output)
        .unwrap();
    assert!(calls(&map()).is_empty());
    // A repeated generated callee or its spelling in a string must never
    // be paired with a source call solely by its ordinal position.
    let index = |name: &str| {
        module
            .program()
            .functions
            .iter()
            .position(|f| f.name == name)
            .unwrap()
    };
    let caller = index("both");
    let a = index(entries[0]["linked"].as_str().unwrap());
    let b = index(entries[1]["linked"].as_str().unwrap());
    fs::write(&output,format!("function __fn{caller}(x){{\nconst s=\"__fn{b}(x)\";return __fn{a}(__fn{a}(x));}}\nfunction helper(){{return __fn{b}(0);}}")).unwrap();
    Maps::new(&loaded.files, &module)
        .unwrap()
        .javascript(&output)
        .unwrap();
    assert!(calls(&map()).is_empty());
}

#[test]
fn reference_overloads_are_complete_and_numeric_signatures_typecheck() {
    use verified_language::{primitives, word};
    let catalog = development::index::reference("");
    let entries = catalog["builtins"].as_array().unwrap();
    let methods = catalog["methods"].as_array().unwrap();
    for entry in entries.iter().chain(methods) {
        let overloads = entry["overloads"].as_array().unwrap();
        assert!(!overloads.is_empty(), "{entry}");
        for sig in overloads {
            assert!(sig["label"]
                .as_str()
                .unwrap()
                .contains(entry["name"].as_str().unwrap()));
            assert!(!sig["result"].as_str().unwrap().is_empty());
            for p in sig["parameters"].as_array().unwrap() {
                assert!(!p["name"].as_str().unwrap().is_empty());
                assert!(!p["type"].as_str().unwrap().is_empty());
            }
        }
    }
    let mut source = "module BuiltinCheck;\n".to_owned();
    let mut i = 0;
    for name in primitives::NAMES.iter().chain(word::NAMES) {
        let found = entries
            .iter()
            .filter(|e| e["name"] == *name)
            .collect::<Vec<_>>();
        assert_eq!(found.len(), 1, "{name}");
        let expected = if primitives::floating_operation(name) {
            2
        } else if primitives::bit_count(name)
            || word::primitive(name) && word::conversion(name).is_none()
        {
            3
        } else {
            1
        };
        let forms = found[0]["overloads"].as_array().unwrap();
        assert_eq!(forms.len(), expected, "{name}");
        for sig in forms {
            let parameters = sig["parameters"].as_array().unwrap();
            let defs = parameters
                .iter()
                .enumerate()
                .map(|(i, p)| format!("p{i}:{}", p["type"].as_str().unwrap()))
                .collect::<Vec<_>>()
                .join(",");
            let args = (0..parameters.len())
                .map(|i| format!("p{i}"))
                .collect::<Vec<_>>()
                .join(",");
            let return_type = sig["result"].as_str().unwrap();
            source.push_str(&format!(
                "fn sample{i}({defs})->{return_type}{{return {name}({args});}}\n"
            ));
            i += 1;
        }
    }
    let path = dir("signatures").join("table.ink");
    let mut sources = Overlays::default();
    sources.documents.insert(path.clone(), source);
    let checked = modules::load_from(path, &sources, ModuleLimits::DEVELOPMENT).unwrap();
    assert_eq!(checked.program.functions.len(), i);
    for item in methods.iter().filter(|m| m["receiver"] == "Table<K, V>") {
        let name = item["name"].as_str().unwrap();
        assert_eq!(
            item["receiver_access"],
            if [
                "get",
                "contains",
                "keys",
                "values",
                "sum_by",
                "count_where",
                "intersect_keys",
                "shared_keys"
            ]
            .contains(&name)
            {
                "read"
            } else {
                "write"
            }
        );
    }
    let writes = development::index::reference("write permission");
    assert!(writes["methods"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["name"] == "replace"));
    assert!(methods
        .iter()
        .any(|m| m["name"] == "map_parallel" && m["overloads"][0]["result"] == "Buffer<T>"));
}

#[test]
fn lsp_builtin_overloads_and_imported_parameter_help() {
    let dir = dir("argument-help");
    let uri = format!("file://{}", dir.to_string_lossy().replace(' ', "%20"));
    let file = format!("{uri}/main.ink");
    let text="module Main;\nimport \"std:random\" as rng;\nfn f(x:u32)->u32{return rotate_left(x, 7);}\nfn g()->u32{return rng.word_v1(rotate_left(4,2), 8);}\nfn h(xs:List<u32>)->u32{return xs.at_or(0, 18);}";
    let request = |id: u32, op: &str, needle: &str| {
        let prefix = &text[..text.find(needle).unwrap() + needle.len()];
        let line = prefix.matches('\n').count();
        let character = prefix.rsplit('\n').next().unwrap().encode_utf16().count();
        json!({"id":id,"method":format!("textDocument/{op}"),"params":{"textDocument":{"uri":file},"position":{"line":line,"character":character}}})
    };
    let replies = protocol(vec![
        json!({"id":1,"method":"initialize","params":{"rootUri":uri}}),
        json!({"method":"textDocument/didOpen","params":{"textDocument":{"uri":file,"version":1,"languageId":"ink","text":text}}}),
        request(2, "signatureHelp", "rotate_left(x, "),
        request(3, "signatureHelp", "rotate_left(4,2), "),
        request(4, "hover", "return rotate_le"),
        request(5, "completion", "return rotate_le"),
        request(6, "signatureHelp", "xs.at_or(0, "),
        request(7, "signatureHelp", "return rotate"),
        json!({"id":8,"method":"shutdown","params":null}),
        json!({"method":"exit"}),
    ]);
    let result = |i: u32| &replies.iter().find(|r| r["id"] == i).unwrap()["result"];
    assert_eq!(
        result(1)["capabilities"]["signatureHelpProvider"]["triggerCharacters"],
        json!(["(", ","])
    );
    assert_eq!(result(2)["activeParameter"], 1);
    assert_eq!(result(2)["signatures"].as_array().unwrap().len(), 3);
    assert_eq!(
        result(2)["signatures"][0]["parameters"][1]["label"],
        "count: u32"
    );
    assert_eq!(result(3)["activeParameter"], 1);
    assert_eq!(
        result(3)["signatures"][0]["parameters"][1]["label"],
        "counter:u32"
    );
    assert!(result(4)["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("rotate_left(value: i32, count: u32)"));
    let item = result(5)["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["label"] == "repeat_until")
        .unwrap();
    assert!(item["documentation"]
        .as_str()
        .unwrap()
        .contains("fn(u32, A) -> A"));
    assert!(result(6)["signatures"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["label"].as_str().unwrap().starts_with("List<T>.at_or")));
    assert!(result(7).is_null());
}

#[test]
fn lsp_distinguishes_pure_functions_and_actions_and_shows_standard_notes() {
    let dir = dir("author-help");
    let uri = format!("file://{}", dir.to_string_lossy().replace(' ', "%20"));
    let file = format!("{uri}/main.ink");
    // The pure method is intentionally invalid. Completion should not suggest
    // it, but hovering the written name should explain how to fix the call.
    let text = r#"module Main;
import "std:random" as rng;
fn draw()->Option<u32>{return rng.weighted_v1(0,0,[1,2]);}
fn read_value(value:Option<u32>)->u32{return value.unwrap_or(0);}
query lookup(other:Option<u32>)->u32{return other.unwrap_or(0);}"#;
    let request = |id: u32, op: &str, needle: &str| {
        let prefix = &text[..text.find(needle).unwrap() + needle.len()];
        let line = prefix.matches('\n').count();
        let character = prefix.rsplit('\n').next().unwrap().encode_utf16().count();
        json!({"id":id,"method":format!("textDocument/{op}"),"params":{"textDocument":{"uri":file},"position":{"line":line,"character":character}}})
    };
    let replies = protocol(vec![
        json!({"id":1,"method":"initialize","params":{"rootUri":uri}}),
        json!({"method":"textDocument/didOpen","params":{"textDocument":{"uri":file,"version":1,"languageId":"ink","text":text}}}),
        request(2, "completion", "return value."),
        request(3, "completion", "return other."),
        request(4, "hover", "return value.unwrap"),
        request(5, "hover", "return rng.weighted"),
        request(6, "completion", "return rng."),
        json!({"id":7,"method":"shutdown","params":null}),
        json!({"method":"exit"}),
    ]);
    let result = |i: u32| &replies.iter().find(|r| r["id"] == i).unwrap()["result"];
    let offers = |i, name: &str| {
        result(i)["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["label"] == name)
    };
    assert!(offers(2, "map"));
    assert!(!offers(2, "unwrap_or"));
    assert!(offers(3, "unwrap_or"));
    assert!(result(4)["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("match value"));
    assert!(result(5)["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("Zero weights never win"));
    assert!(result(6)["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["label"] == "weighted_v1"
            && s["documentation"].as_str().unwrap().contains("zero-based")));
}

#[test]
fn lsp_local_scope_record_fields_and_outline_expiry() {
    let root = dir("local-fields");
    let uri = format!("file://{}", root.to_string_lossy().replace(' ', "%20"));
    let doc = format!("{uri}/a.ink");
    fs::write(
        root.join("b.ink"),
        "module B;\nrecord V { /*🖋*/ is_enabled:Bool, pos:List<u32>, }",
    )
    .unwrap();
    let src="module A;\nimport \"b.ink\" as b;\nrecord R { age:u32, name:String, }\nfn pick(r:R, remote:b.V, xs:List<u32>)->u32 {\nlet copy:R=r;\nif remote.is_enabled {let hidden:u32=7;return hidden;}\nreturn copy.age+xs.at_or(0,0);\n}";
    let at = |id: usize, method: &str, s: &str| {
        let n = src.find(s).unwrap() + s.len();
        let before = &src[..n];
        let pos = json!({"line":before.matches('\n').count(),"character":before.rsplit('\n').next().unwrap().encode_utf16().count()});
        json!({"id":id,"method":format!("textDocument/{method}"),"params":{"textDocument":{"uri":doc},"position":pos}})
    };
    let replies = protocol(vec![
        json!({"id":1,"method":"initialize","params":{"rootUri":uri}}),
        json!({"method":"textDocument/didOpen","params":{"textDocument":{"uri":doc,"version":1,"languageId":"ink","text":src}}}),
        at(2, "completion", "remote."),
        at(3, "definition", "remote.is_"),
        at(4, "completion", "copy."),
        at(5, "definition", "copy.ag"),
        at(6, "completion", "xs."),
        at(7, "completion", "return copy"),
        at(8, "definition", "return cop"),
        at(9, "documentSymbol", "module "),
        json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":doc,"version":2},"contentChanges":[{"text":"module A;\n/*🖋*/ fn revised()->u32{return 42;}"}]}}),
        at(10, "documentSymbol", "module "),
        json!({"id":11,"method":"shutdown","params":null}),
        json!({"method":"exit"}),
    ]);
    let result = |i: usize| &replies.iter().find(|r| r["id"] == i).unwrap()["result"];
    let labels = |i| {
        result(i)["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["label"].as_str().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(labels(2), ["is_enabled", "pos"]);
    assert_eq!(result(3)["uri"], format!("{uri}/b.ink"));
    assert_eq!(
        result(3)["range"]["start"],
        json!({"line":1,"character":"record V { /*🖋*/ ".encode_utf16().count()})
    );
    assert_eq!(labels(4), ["age", "name"]);
    assert_eq!(result(5)["uri"], doc);
    assert_eq!(
        result(5)["range"]["start"],
        json!({"line":2,"character":11})
    );
    assert!(
        labels(6).contains(&"map") && !labels(6).contains(&"put") && !labels(6).contains(&"push")
    );
    assert!(
        labels(7).contains(&"copy") && labels(7).contains(&"xs") && !labels(7).contains(&"hidden")
    );
    assert_eq!(result(8)["range"]["start"], json!({"line":4,"character":4}));
    assert_eq!(result(9).as_array().unwrap().len(), 2);
    assert_eq!(result(10).as_array().unwrap().len(), 1);
    assert_eq!(result(10)[0]["name"], "revised");
    assert_eq!(
        result(10)[0]["range"]["start"],
        json!({"line":1,"character":"/*🖋*/ fn ".encode_utf16().count()})
    );
}

#[test]
fn imported_elaboration_and_generated_terms_point_to_their_written_occurrence() {
    let dir = dir("specialised-sites");
    let root = dir.join("root.ink");
    let lib = dir.join("lib.ink");
    fs::write(
        &root,
        "module Root; import \"lib.ink\" as l; fn main()->u32{return l.run();}",
    )
    .unwrap();
    let check = |source: &str, expected: &str| {
        fs::write(&lib, source).unwrap();
        let err = modules::load(&root).err().expect("example must fail");
        let d = development::diagnostic(&err, None);
        assert_eq!(d["path"], json!(lib), "{err}");
        let offset = source.rfind(expected).unwrap();
        let line = source[..offset].matches('\n').count() + 1;
        let column = source[..offset]
            .rsplit('\n')
            .next()
            .unwrap()
            .chars()
            .count()
            + 1;
        assert_eq!(d["line"], line, "{err}");
        assert_eq!(d["column"], column, "{err}");
        assert_eq!(d["end_column"], column + expected.chars().count(), "{err}");
        assert!(!err.contains("ink_m"), "{err}");
    };
    check("module Lib;\nfn id<T>(x:T)->T{return x;}\nfn run()->u32{let n=id<u32>(9);return id<u32,Bool>(9);}","id<u32,Bool>(9)");
    check("module Lib;\nfn broken<T>(x:T)->u32{let y=false;return false;}\nfn run()->u32{return broken<u32>(0);}","false");
    check(
        "module Lib;\nfn run()->u32{let t=!false;return ((false));}",
        "false",
    );
    check("module Lib;\nfn id<T>(x:T)->T{return x;}\nfn run()->u32{let earlier=id<Bool>(true);return id<Bool>(true);}","id<Bool>(true)");
}

#[test]
fn saved_buffers_keep_source_sites_after_the_files_change() {
    let dir = dir("immutable-sites");
    let root = dir.join("main.ink");
    let lib = dir.join("lib.ink");
    let code = "module Root; import \"lib.ink\" as l; fn run()->u32{return l.inc(2)+l.inc(2);}";
    fs::write(&root, code).unwrap();
    fs::write(&lib, "module Lib; fn inc(x:u32)->u32{return x+1;}").unwrap();
    let loaded = modules::load(&root).unwrap();
    fs::write(&root, "malformed text").unwrap();
    fs::write(&lib, "malformed text").unwrap();
    let map = loaded.source_map().unwrap();
    let left = map.get("run", 1).unwrap();
    let right = map.get("run", 3).unwrap();
    assert_eq!((left.file, left.start), (0, code.find("l.inc").unwrap()));
    assert_eq!((right.file, right.start), (0, code.rfind("l.inc").unwrap()));
    assert_eq!(&code[right.start..right.end], "l.inc(2)");
    let name = &loaded.files[1].declarations[0].linked;
    let s = map.get(name, 0).unwrap();
    assert_eq!(s.file, 1);
    assert_eq!(&loaded.files[s.file].source[s.start..s.end], "x+1");
}

#[test]
fn reference_steps_cover_repetitions_optimized_away_calls_and_utf16_breakpoints() {
    let root = dir("debug-repeat").join("steps.ink");
    let text="module D;\nfn add(n:u32)->u32{return n+1;}\nfn run(n:u32)->u32{let unused=add(n);let icon=\"🌱\";return add(n)+add(n);}";
    fs::write(&root, text).unwrap();
    let (ok, trace) = cli(&["debug", root.to_str().unwrap(), "run", "[3]"]);
    assert!(ok, "{trace}");
    assert_eq!(trace["reply"]["value"], 8);
    let events = trace["events"].as_array().unwrap();
    let site = |n: usize| &trace["sites"][events[n]["site"].as_u64().unwrap() as usize];
    let calls = (0..events.len())
        .filter(|&n| site(n)["excerpt"] == "add(n)" && site(n)["generated"] == false)
        .collect::<Vec<_>>();
    assert_eq!(calls.len(), 3, "{trace}");
    for (&id, location) in calls
        .iter()
        .zip(text.match_indices("add(n)").map(|(i, _)| i))
    {
        let point = site(id);
        assert_eq!(point["bytes"], json!([location, location + 6]));
        let line = text[..location].rsplit('\n').next().unwrap();
        assert_eq!(point["column"], line.chars().count() + 1);
        assert_eq!(
            point["range"]["start"]["character"],
            line.encode_utf16().count()
        );
        assert_eq!(events[id]["value"], 4);
    }
    let repeated = (0..events.len())
        .filter(|&n| site(n)["declaration"] == "add" && site(n)["ordinal"] == 0)
        .map(|n| events[n]["visit"].clone())
        .collect::<Vec<_>>();
    assert_eq!(repeated, vec![json!(1), json!(2), json!(3)]);
    let requests = [
        json!({"op":"debug","entry":"run","arguments":[3]}),
        json!({"op":"step","mode":"seek","index":calls[1]}),
        json!({"op":"step","mode":"in"}),
        json!({"op":"step","mode":"back"}),
        json!({"op":"step","mode":"over"}),
        json!({"op":"step","mode":"reverse_continue","line":3,"column":site(calls[1])["column"]}),
        json!({"op":"step","mode":"continue","line":3,"column":site(calls[2])["column"]}),
        json!({"op":"step","mode":"in"}),
        json!({"op":"step","mode":"out"}),
        json!({"op":"step","mode":"seek","index":99999}),
        json!({"op":"step","mode":"back"}),
        json!({"op":"trace"}),
        json!({"op":"debug","entry":"run","arguments":[3],"limit":2}),
        json!({"op":"debug","entry":"run","arguments":[3],"limit":0}),
    ];
    let mut process = Command::new(env!("CARGO_BIN_EXE_ink"))
        .args(["dev", root.to_str().unwrap(), "--stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = process.stdin.take().unwrap();
    for request in requests {
        writeln!(input, "{request}").unwrap();
    }
    drop(input);
    let out = process.wait_with_output().unwrap();
    assert!(out.status.success());
    let steps = std::str::from_utf8(&out.stdout)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .collect::<Vec<_>>();
    let first = calls[1];
    for (i, n) in [
        first,
        first + 1,
        first,
        calls[2],
        first,
        calls[2],
        calls[2] + 1,
        events.len(),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(steps[i + 2]["result"]["index"], n, "{}", steps[i + 2]);
    }
    assert_eq!(steps[10]["ok"], false);
    assert_eq!(steps[11]["result"]["index"], events.len() - 1);
    assert_eq!(steps[12]["result"], trace);
    assert_eq!(steps[13]["result"]["truncated"], true);
    assert_eq!(steps[13]["result"]["reply"]["value"], 8);
    assert_eq!(steps[14]["ok"], false);
}

#[test]
fn stateful_debug_is_a_private_preview_with_real_cell_sites_and_no_duplicate_events() {
    let path = dir("debug-cells").join("counter.ink");
    let mut files = Overlays::default();
    let source = include_str!("../examples/packages/counter/lib.ink");
    files.documents.insert(path.clone(), source.into());
    let mut live = Live::default();
    live.reload(&path, &files, false).unwrap();
    live.call("add", json!([4])).unwrap();
    let preview = live.debug("add", &json!([7]), None).unwrap();
    assert_eq!(preview["reply"]["result"]["value"], 11);
    assert_eq!(preview["history"], 1);
    assert_eq!(live.history_len(), 1);
    let trace = live.trace().unwrap();
    let authored = trace["sites"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["generated"] == false)
        .map(|s| s["excerpt"].as_str().unwrap())
        .collect::<Vec<_>>();
    for term in [
        "Current = Count { value:clamp(Current.value+n) }",
        "clamp(Current.value+n)",
        "Current.value+n",
        "Current.value",
        "Current",
        "n",
    ] {
        assert!(authored.contains(&term), "missing {term} from {authored:?}");
    }
    files.documents.insert(path.clone(), "unparseable".into());
    assert!(live.reload(&path, &files, false).is_err());
    assert_eq!(live.trace().unwrap(), trace);
    assert_eq!(
        live.debug("add", &json!([7]), Some(2)).unwrap()["reply"],
        preview["reply"]
    );
    assert_eq!(live.call("add", json!([7])).unwrap(), preview["reply"]);
    assert!(live.trace().is_err());
    assert_eq!(live.history_len(), 2);
    live.debug("add", &json!([3]), None).unwrap();
    live.rewind(1).unwrap();
    assert!(live.trace().is_err());
    assert_eq!(live.call("add", json!([1])).unwrap()["result"]["value"], 5);
}

// One build-cache command: status, standard output and the cache decisions
// reported on standard error.
fn cached(cwd: &Path, args: &[&str], settings: &[(&str, &str)]) -> (bool, String, Vec<String>) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ink"));
    command
        .current_dir(cwd)
        .args(args)
        .env_remove("INK_BUILD_CACHE")
        .env("INK_BUILD_CACHE_LOG", "1");
    for (name, value) in settings {
        command.env(name, value);
    }
    let result = command.output().unwrap();
    let decisions = String::from_utf8(result.stderr)
        .unwrap()
        .lines()
        .filter_map(|line| line.strip_prefix("ink build cache: "))
        .map(|line| line.split(' ').next().unwrap().to_owned())
        .collect();
    (
        result.status.success(),
        String::from_utf8(result.stdout).unwrap(),
        decisions,
    )
}

#[test]
fn build_cache_repeats_a_fresh_build_only_while_every_input_is_unchanged() {
    let root = dir("build-cache");
    let on = [("INK_BUILD_CACHE", "cache")];
    fs::write(
        root.join("lib.ink"),
        "module Lib;\nfn scale(x:u32)->u32{return x*3;}",
    )
    .unwrap();
    fs::write(
        root.join("main.ink"),
        r#"module Main; import "lib.ink" as l; fn run(x:u32)->u32{return l.scale(x)+1;}"#,
    )
    .unwrap();
    let build = |out: &str| ["build", "main.ink", "--target", "javascript", "-o", out].map(String::from);
    let run = |out: &str, settings: &[(&str, &str)]| {
        let words = build(out);
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        cached(&root, &words, settings)
    };
    let outputs = |out: &str| {
        (
            fs::read(root.join(out)).unwrap(),
            fs::read(root.join(format!("{out}.plan.json"))).unwrap(),
        )
    };

    // Without the setting nothing is consulted or written.
    let (ok, plain_stdout, decisions) = run("plain.mjs", &[]);
    assert!(ok && decisions.is_empty());
    assert!(!root.join("cache").exists());
    let plain = outputs("plain.mjs");

    // The first cached build runs the compiler; the second does not. Both
    // match the uncached files and repeat its message with their own path.
    let (ok, first_stdout, decisions) = run("a.mjs", &on);
    assert!(ok);
    assert_eq!(decisions, ["miss", "stored"]);
    assert_eq!(outputs("a.mjs"), plain);
    assert_eq!(first_stdout, plain_stdout.replace("plain.mjs", "a.mjs"));
    let (ok, second_stdout, decisions) = run("deep/b.mjs", &on);
    assert!(ok);
    assert_eq!(decisions, ["hit"]);
    assert_eq!(outputs("deep/b.mjs"), plain);
    assert_eq!(second_stdout, plain_stdout.replace("plain.mjs", "deep/b.mjs"));

    // A changed import, a changed setting and a different source spelling
    // are each a different request.
    fs::write(
        root.join("lib.ink"),
        "module Lib;\nfn scale(x:u32)->u32{return x*5;}",
    )
    .unwrap();
    let (ok, _, decisions) = run("c.mjs", &on);
    assert!(ok);
    assert_eq!(decisions, ["miss", "stored"]);
    let edited = outputs("c.mjs");
    assert_ne!(edited.0, plain.0);
    let (ok, _, _) = run("fresh.mjs", &[]);
    assert!(ok);
    assert_eq!(outputs("fresh.mjs"), edited);
    let (_, _, decisions) = run("d.mjs", &[on[0], ("INK_UNRELATED_SETTING", "1")]);
    assert_eq!(decisions, ["miss", "stored"]);
    let (_, _, decisions) = cached(
        &root,
        &["build", "./main.ink", "--target", "javascript", "-o", "e.mjs"],
        &on,
    );
    assert_eq!(decisions, ["miss", "stored"]);
    assert_eq!(outputs("e.mjs").0, edited.0);

    // Restoring the earlier source finds the earlier entry again.
    fs::write(
        root.join("lib.ink"),
        "module Lib;\nfn scale(x:u32)->u32{return x*3;}",
    )
    .unwrap();
    let (_, _, decisions) = run("f.mjs", &on);
    assert_eq!(decisions, ["hit"]);
    assert_eq!(outputs("f.mjs"), plain);

    // Other options and targets never touch the cache.
    let (ok, _, decisions) = cached(
        &root,
        &["build", "main.ink", "--target", "javascript", "-o", "g.mjs", "--source-map"],
        &on,
    );
    assert!(ok && decisions.is_empty());

    // A failing source reports its own error and leaves nothing behind.
    fs::write(root.join("bad.ink"), "module Bad;\nfn f()->u32{return false;}").unwrap();
    let (ok, _, decisions) = cached(
        &root,
        &["build", "bad.ink", "--target", "javascript", "-o", "bad.mjs"],
        &on,
    );
    assert!(!ok);
    assert_eq!(decisions, ["miss"]);
    let (ok, _, decisions) = cached(
        &root,
        &["build", "bad.ink", "--target", "javascript", "-o", "bad.mjs"],
        &on,
    );
    assert!(!ok);
    assert_eq!(decisions, ["miss"]);
}

#[test]
fn build_cache_rebuilds_over_a_damaged_entry_and_caches_checks() {
    let root = dir("build-cache-damage");
    let on = [("INK_BUILD_CACHE", "cache")];
    fs::write(
        root.join("main.ink"),
        "module Main;\nfn run(x:u32)->u32{return x+1;}",
    )
    .unwrap();
    let build = ["build", "main.ink", "--target", "javascript", "-o", "a.mjs"];
    let (ok, _, decisions) = cached(&root, &build, &on);
    assert!(ok);
    assert_eq!(decisions, ["miss", "stored"]);
    let expected = fs::read(root.join("a.mjs")).unwrap();

    // Find the stored JavaScript and damage it in three different ways.
    let stored = || {
        let mut found = vec![];
        let mut pending = vec![root.join("cache")];
        while let Some(path) = pending.pop() {
            for entry in fs::read_dir(path).unwrap() {
                let entry = entry.unwrap().path();
                if entry.is_dir() {
                    pending.push(entry);
                } else if entry.file_name().unwrap() == "0" {
                    found.push(entry);
                }
            }
        }
        assert_eq!(found.len(), 1, "{found:?}");
        found.pop().unwrap()
    };
    for damage in 0..3 {
        let blob = stored();
        let mut bytes = fs::read(&blob).unwrap();
        match damage {
            0 => bytes.truncate(bytes.len() / 2),
            1 => {
                let middle = bytes.len() / 2;
                bytes[middle] ^= 0x55;
            }
            _ => fs::write(
                blob.with_file_name("manifest.json"),
                br#"{"format":"ink-build-cache-v2"}"#,
            )
            .unwrap(),
        }
        fs::write(&blob, bytes).unwrap();
        fs::remove_file(root.join("a.mjs")).unwrap();
        let (ok, _, decisions) = cached(&root, &build, &on);
        assert!(ok, "damage {damage}");
        assert_eq!(decisions, ["damaged", "stored"], "damage {damage}");
        assert_eq!(fs::read(root.join("a.mjs")).unwrap(), expected);
        let (_, _, decisions) = cached(&root, &build, &on);
        assert_eq!(decisions, ["hit"], "damage {damage}");
    }

    // A check repeats its exact line, and an edit is a different request.
    let check = ["check", "main.ink", "--json"];
    let (ok, plain, decisions) = cached(&root, &check, &[]);
    assert!(ok && decisions.is_empty());
    let (ok, first, decisions) = cached(&root, &check, &on);
    assert!(ok);
    assert_eq!(decisions, ["miss", "stored"]);
    let (ok, second, decisions) = cached(&root, &check, &on);
    assert!(ok);
    assert_eq!(decisions, ["hit"]);
    assert_eq!((first, second), (plain.clone(), plain.clone()));
    fs::write(
        root.join("main.ink"),
        "module Main;\nfn run(x:u32)->u32{return x+2;}",
    )
    .unwrap();
    let (ok, edited, decisions) = cached(&root, &check, &on);
    assert!(ok);
    assert_eq!(decisions, ["miss", "stored"]);
    assert_ne!(edited, plain);
    fs::write(root.join("main.ink"), "module Main;\nfn run(x:u32)->u32{return false;}").unwrap();
    let (ok, failed, decisions) = cached(&root, &check, &on);
    assert!(!ok);
    assert_eq!(decisions, ["miss"]);
    assert!(failed.contains(r#""ok":false"#));
}

// Allocation counts are exact and repeatable, unlike timings, so a change
// that makes the compiler allocate much more fails here on any machine.
#[test]
fn ordinary_commands_stay_within_their_recorded_allocation_counts() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = dir("allocations");
    let budgets: Value =
        serde_json::from_slice(&fs::read(root.join("tests/allocation-budgets.json")).unwrap())
            .unwrap();
    assert_eq!(budgets["schema"], 1);
    let headroom = budgets["headroom_percent"].as_u64().unwrap();
    let count = |args: &[String], counting: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ink"));
        command
            .current_dir(root)
            .args(args)
            .env_remove("INK_BUILD_CACHE")
            .env_remove("INK_ALLOC_STATS");
        if counting {
            command.env("INK_ALLOC_STATS", "1");
        }
        let result = command.output().unwrap();
        assert!(result.status.success(), "{args:?}");
        let stderr = String::from_utf8(result.stderr).unwrap();
        let stats = stderr
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .find_map(|line| line.get("ink_alloc_stats").cloned());
        (result.stdout, stats)
    };
    for command in budgets["commands"].as_array().unwrap() {
        let args: Vec<String> = command["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|word| word.as_str().unwrap().replace("{out}", out.to_str().unwrap()))
            .collect();
        let recorded = command["allocations"].as_u64().unwrap();
        let (plain_stdout, silent) = count(&args, false);
        assert!(silent.is_none(), "{args:?} reported counts without the setting");
        let (stdout, first) = count(&args, true);
        let (_, second) = count(&args, true);
        // Counting changes neither the result nor, between runs, the count.
        assert_eq!(stdout, plain_stdout, "{args:?}");
        assert_eq!(first, second, "{args:?}");
        let stats = first.unwrap();
        let allocations = stats["allocations"].as_u64().unwrap();
        assert!(allocations > 0 && stats["peak_live_bytes"].as_u64().unwrap() > 0);
        assert!(
            allocations <= recorded + recorded * headroom / 100,
            "{args:?} made {allocations} allocations; {recorded} recorded with {headroom}% headroom. \
             If the increase is intended, update tests/allocation-budgets.json."
        );
    }
}

#[test]
fn deep_composition_runs_without_an_opt_in() {
    let root = dir("deep-tests");
    let file = root.join("composed.test.ink");
    // Each independently checked body is shallow. Their left operands
    // compose to 24 * (18 additions + a weight-four call) at runtime.
    let mut source = String::from("module Composed; fn layer_0(x:u64)->u64{return x;}\n");
    for i in 1..=24 {
        let body = (0..18).fold(format!("layer_{}(x)", i - 1), |e, _| format!("({e}+1)"));
        source.push_str(&format!("fn layer_{i}(x:u64)->u64{{return {body};}}\n"));
    }
    source.push_str("fn test_chain(seed:u64)->Bool{return layer_24(seed)==seed+432;}");
    fs::write(&file, source).unwrap();
    let path = file.to_str().unwrap();
    let (ok, ordinary) = cli(&["test", path, "--seed", "3"]);
    assert!(ok, "{ordinary}");
    assert_eq!(ordinary["tests"][0]["status"], "passed");
    // The old flag is still accepted and changes nothing.
    let (ok, deep) = cli(&["test", "--deep-tests", path, "--seed", "3"]);
    assert!(ok, "{deep}");
    assert_eq!(deep, ordinary);
    let (ok, listed) = cli(&["test", path, "--deep-tests", "--list"]);
    assert!(ok, "{listed}");
    assert_eq!(listed["tests"][0]["status"], "listed");
    assert_eq!(listed["tests"][0]["fuel"], 0);
}

#[test]
fn deep_tests_still_bound_recursion_and_preserve_fuel() {
    let root = dir("deep-recursion");
    let file = root.join("depth.test.ink");
    fs::write(
        &file,
        "module Depth; fn descend(n:u64)->u64{return choose(n>0,descend(n-1)+1,0);}
         fn test_depth(seed:u64)->Bool{return descend(seed)==seed;}",
    )
    .unwrap();
    let path = file.to_str().unwrap();
    let (ok, shallow) = cli(&["test", path, "--seeds", "2:6"]);
    assert!(ok, "{shallow}");
    let (ok, same) = cli(&["test", path, "--seeds", "2:6", "--deep-tests"]);
    assert!(ok, "{same}");
    assert_eq!(same, shallow);
    let (ok, deep) = cli(&["test", path, "--deep-tests", "--seed", "10000"]);
    assert!(!ok);
    let case = &deep["tests"][0];
    assert_eq!(case["error"], "interpreter evaluation nesting limit exceeded");
    assert_eq!(case["replay"], "it1-10000-test_depth");
    let (_, again) = cli(&["test", path, "--deep-tests", "--replay", "it1-10000-test_depth"]);
    assert_eq!(again, deep);
}

#[test]
fn seeded_tests_run_each_seed_and_replay_the_failing_one() {
    let root = dir("seeded");
    let file = root.join("seeded.test.ink");
    fs::write(
        &file,
        "module Seeded;\n\
         fn test_plain()->Bool{return true;}\n\
         fn test_small(seed:u64)->Bool{return seed<5;}\n\
         fn test_all(seed:u64)->Bool{return seed+1>seed;}",
    )
    .unwrap();
    let path = file.to_str().unwrap();
    let case = |result: &Value, name: &str| {
        result["tests"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == name)
            .unwrap_or_else(|| panic!("no {name} in {result}"))
            .clone()
    };

    // Seeds 0 to 7 by default. A seeded test stops at its first failing seed
    // and names it; an unseeded test reports as before.
    let (ok, result) = cli(&["test", path]);
    assert!(!ok);
    assert_eq!(result["failures"], 1);
    let plain = case(&result, "test_plain");
    assert_eq!(plain["status"], "passed");
    assert!(plain.get("seeds").is_none() && plain.get("replay").is_none());
    let all = case(&result, "test_all");
    assert_eq!((&all["status"], &all["seeds"]), (&json!("passed"), &json!(8)));
    assert!(all.get("seed").is_none());
    let small = case(&result, "test_small");
    assert_eq!(small["status"], "failed");
    assert_eq!(small["error"], "test returned false");
    assert_eq!((&small["seeds"], &small["seed"]), (&json!(6), &json!(5)));
    assert_eq!(small["replay"], "it1-5-test_small");

    // One seed, a range, and the token each select exactly what they name.
    let (ok, result) = cli(&["test", path, "--seed", "3"]);
    assert!(ok);
    assert_eq!(case(&result, "test_small")["seeds"], 1);
    let (ok, result) = cli(&["test", path, "--seeds", "5:7"]);
    assert!(!ok);
    assert_eq!(case(&result, "test_small")["seed"], 5);
    assert_eq!(case(&result, "test_all")["seeds"], 2);
    let (ok, result) = cli(&["test", path, "--replay", "it1-5-test_small"]);
    assert!(!ok);
    assert_eq!(result["tests"].as_array().unwrap().len(), 1);
    assert_eq!(result["tests"][0]["replay"], "it1-5-test_small");
    let (ok, result) = cli(&["test", path, "--replay", "it1-4-test_small"]);
    assert!(ok);
    assert_eq!(result["tests"].as_array().unwrap().len(), 1);
    assert_eq!(result["tests"][0]["status"], "passed");

    // A token cannot name an unseeded test, and a listing runs nothing.
    let (ok, result) = cli(&["test", path, "--replay", "it1-1-test_plain"]);
    assert!(!ok);
    assert_eq!(result["tests"][0]["error"], "a replay token names a seeded test");
    let (ok, result) = cli(&["test", path, "--list"]);
    assert!(ok);
    assert!(result["tests"].as_array().unwrap().iter().all(|t| t["status"] == "listed"));

    // Malformed selections are refused before any file is read.
    for bad in [
        &["--seed"][..],
        &["--seed", "x"],
        &["--seeds", "4"],
        &["--seeds", "7:7"],
        &["--seeds", "0:65537"],
        &["--replay", "test_small"],
        &["--replay", "it1-x-test_small"],
        &["--replay", "it1-5-other"],
        &["--seed", "1", "--seeds", "0:2"],
        &["--unknown"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_ink"))
            .args(["test", path])
            .args(bad)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{bad:?}");
        assert!(output.stdout.is_empty(), "{bad:?}");
    }

    // Only a single u64 parameter makes a seeded test.
    fs::write(
        &file,
        "module Seeded;\nfn test_other(x:u32)->Bool{return x<5;}",
    )
    .unwrap();
    let (ok, result) = cli(&["test", path]);
    assert!(!ok);
    assert_eq!(
        result["tests"][0]["error"],
        "expected fn test_name()->Bool or fn test_name(seed:u64)->Bool"
    );
}

#[test]
fn plain_javascript_reuses_one_checked_output_after_source_only_edits() {
    let root = dir("javascript-source-cache");
    let on = [("INK_BUILD_CACHE", "cache")];
    let source = "module Main; import \"lib.ink\" as l; fn run(x:u32)->u32{return l.inc(x);}";
    let helper = "module Lib; fn inc(x:u32)->u32{return x+1;}";
    fs::write(root.join("main.ink"), source).unwrap();
    fs::write(root.join("lib.ink"), helper).unwrap();
    let run = |file: &str| {
        cached(
            &root,
            &["build", "main.ink", "--target", "javascript", "-o", file],
            &on,
        )
    };
    let outputs = |file: &str| {
        (
            fs::read(root.join(file)).unwrap(),
            fs::read(root.join(format!("{file}.plan.json"))).unwrap(),
        )
    };
    let (ok, _, decisions) = run("first.mjs");
    assert!(ok);
    assert_eq!(decisions, ["miss", "stored"]);
    let first = outputs("first.mjs");
    fs::write(root.join("lib.ink"), format!("// New comment\n{helper}\n")).unwrap();
    let (ok, line, decisions) = run("second.mjs");
    assert!(ok);
    assert_eq!(decisions, ["miss", "reused", "stored"]);
    assert!(line.contains("second.mjs"));
    assert_eq!(first, outputs("second.mjs"));
    assert_eq!(run("third.mjs").2, ["hit"]);
    fs::write(root.join("main.ink"), format!("\n\n{source}")).unwrap();
    assert_eq!(run("fourth.mjs").2, ["miss", "reused", "stored"]);
    assert_eq!(first, outputs("fourth.mjs"));

    let entries = || {
        let mut all = vec![];
        for folder in fs::read_dir(root.join("cache/v2")).unwrap() {
            for item in fs::read_dir(folder.unwrap().path()).unwrap() {
                all.push(item.unwrap().path());
            }
        }
        all
    };
    let entries_before = entries();
    assert_eq!(
        entries_before
            .iter()
            .filter(|p| p.join("manifest.json").is_file())
            .count(),
        1
    );
    let links: Vec<_> = entries_before
        .iter()
        .filter(|p| p.extension().is_some_and(|x| x == "ref"))
        .collect();
    assert_eq!(links.len(), 3);

    fs::write(root.join("lib.ink"), helper.replace("+1", "+2")).unwrap();
    assert_eq!(run("changed.mjs").2, ["miss", "stored"]);
    let changed = outputs("changed.mjs");
    assert_ne!(changed.0, first.0);
    // A reference copied from a different input must not bypass admission.
    let other = entries()
        .into_iter()
        .find(|p| p.is_file() && !entries_before.contains(p))
        .unwrap();
    fs::copy(links[0], &other).unwrap();
    assert_eq!(run("recovered.mjs").2, ["miss", "reused", "stored"]);
    assert_eq!(changed, outputs("recovered.mjs"));
    fs::write(&other, "../invalid-output").unwrap();
    assert_eq!(run("recovered2.mjs").2, ["miss", "reused", "stored"]);
    assert_eq!(changed, outputs("recovered2.mjs"));

    let output_key = fs::read_to_string(&other).unwrap();
    let manifest = root
        .join("cache/v2")
        .join(&output_key[..2])
        .join(&output_key[..64])
        .join("manifest.json");
    fs::remove_file(&manifest).unwrap();
    assert_eq!(run("repaired.mjs").2, ["damaged", "stored"]);
    assert!(manifest.is_file());
    assert_eq!(run("again.mjs").2, ["hit"]);
    assert_eq!(changed, outputs("again.mjs"));

    // The type checker still rejects a failed edit, including in an import.
    fs::write(root.join("lib.ink"), helper.replace("x+1", "false")).unwrap();
    let (ok, _, decisions) = run("invalid.mjs");
    assert!(!ok);
    assert_eq!(decisions, ["miss"]);
    assert!(!root.join("invalid.mjs").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn javascript_cache_binds_metadata_mode_and_generated_nominal_names() {
    let root = dir("javascript-cache-encoding");
    let source = "module Main; fn to_five(x:u32)->u32 { var n:u32 = x; while n<5 limit 10 { n = n+1; } return n; }";
    let input = root.join("main.ink");
    fs::write(&input, source).unwrap();
    let run = |mode: &str, file: &str| {
        let (ok, _, decisions) = cached(
            &root,
            &[
                "build",
                "main.ink",
                "--js-metadata",
                mode,
                "--target",
                "javascript",
                "-o",
                file,
            ],
            &[("INK_BUILD_CACHE", "cache")],
        );
        assert!(ok);
        let plan: Value =
            serde_json::from_slice(&fs::read(root.join(format!("{file}.plan.json"))).unwrap())
                .unwrap();
        assert_eq!(
            plan["backend"]
                .get("metadata_encoding")
                .and_then(Value::as_str),
            (mode == "parsed").then_some(mode)
        );
        (fs::read(root.join(file)).unwrap(), plan, decisions)
    };
    let (raw, p, first) = run("literal", "raw.mjs");
    let (parsed, q, second) = run("parsed", "parsed.mjs");
    assert_eq!(first, ["miss", "stored"]);
    assert_eq!(second, ["miss", "stored"]);
    assert_ne!(raw, parsed);
    assert_eq!(p["selected_core_sha256"], q["selected_core_sha256"]);
    assert_eq!(run("parsed", "again.mjs").2, ["hit"]);
    // This loop's generated record name incorporates the source digest.
    fs::write(&input, format!("// changed source digest\n{source}")).unwrap();
    let (_, edited, decisions) = run("parsed", "edited.mjs");
    assert_ne!(q["selected_core_sha256"], edited["selected_core_sha256"]);
    assert_eq!(decisions, ["miss", "stored"]);
    assert_eq!(run("literal", "other.mjs").2, ["miss", "stored"]);
    fs::remove_dir_all(root).unwrap();
}
