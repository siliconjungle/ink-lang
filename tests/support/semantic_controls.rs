use std::{path::Path, process::Command};

/// Compare the checked laws with a genuinely empty database. Both readers
/// have the same search code and no installed specialization producers.
pub fn publish(empty: &Path, fixture: &Path, view: &str, extra: &[(&str, &str)]) {
    let r = Command::new("python3")
        .env(
            "PYTHONPATH",
            Path::new(env!("CARGO_MANIFEST_DIR")).join("knowledge"),
        )
        .args([
            "-c",
            // Installed producers can specialize folds even with no stored
            // objects. Give both controls an empty producer catalogue. Only
            // the selected control receives the checked law fixture.
            r#"
from pathlib import Path
import ink_knowledge, json, shutil, sys
path = Path(sys.argv[3])
view = json.loads(path.read_text())
extra = json.loads(sys.argv[4])
if extra:
    names = json.loads((path.parent / 'names.json').read_text())
    for other_view, name in extra:
        objects = json.loads((path.parent / other_view).read_text())['objects']
        ident = names[name]
        assert not objects[ident]['dependencies']
        view['objects'][ident] = objects[ident]
for dest, entries in [(sys.argv[1], []), (sys.argv[2], view['objects'].values())]:
    root = Path(dest)
    ink_knowledge.Store.publish(root, entries, {})
    package = root / 'ink_knowledge'
    shutil.copytree(Path(ink_knowledge.__file__).parent, package, dirs_exist_ok=True,
                    ignore=shutil.ignore_patterns('__pycache__'))
    (package / 'producer-catalog.json').write_text('{"schema":1,"modules":[]}')
"#,
        ])
        .arg(empty)
        .arg(fixture)
        .arg(Path::new("knowledge/store").join(view))
        .arg(serde_json::to_string(extra).unwrap())
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
}
