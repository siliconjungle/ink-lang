//! Build only the trusted compiler guest. This never compiles a user package.
//! The guest workspace has its own lock using a subset of the root lock.
use std::{env, fs, path::PathBuf, process::Command};

#[path = "sandbox/release_guest.rs"]
mod release_guest;
#[path = "runtime/src/toolchain/remap.rs"]
mod remap;

fn examples() {
    use std::fmt::Write;
    println!("cargo:rerun-if-changed=examples");
    let mut files = fs::read_dir("examples")
        .expect("Ink examples")
        .map(|entry| entry.expect("example entry").path())
        .filter(|p| p.extension().is_some_and(|e| e == "ink"))
        .collect::<Vec<_>>();
    files.sort();
    let mut catalog = String::from("&[");
    for path in files {
        let name = path.file_name().unwrap().to_str().unwrap();
        let source = fs::read_to_string(&path).expect("read UTF-8 Ink example");
        writeln!(catalog, "({name:?}, {source:?}),").unwrap();
    }
    catalog.push(']');
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("examples.rs"),
        catalog,
    )
    .unwrap();
}

fn main() {
    examples();
    println!("cargo:rustc-check-cfg=cfg(ink_bundled_guest)");
    println!("cargo:rustc-check-cfg=cfg(ink_portable_build)");
    println!("cargo:rerun-if-env-changed=INK_PORTABLE_BUILD");
    if env::var_os("INK_PORTABLE_BUILD").as_deref() == Some(std::ffi::OsStr::new("1")) {
        println!("cargo:rustc-cfg=ink_portable_build");
    }
    println!("cargo:rerun-if-env-changed=CARGO_HOME");
    println!("cargo:rerun-if-env-changed=INK_SKIP_SANDBOX_BUILD");
    println!("cargo:rerun-if-env-changed=INK_BUILD_GUEST_FILE");
    println!("cargo:rerun-if-env-changed=INK_BUILD_GUEST_PIN");
    for path in [
        "build.rs",
        "runtime/src/toolchain/remap.rs",
        "sandbox/release_guest.rs",
    ]
    .iter()
    .chain(release_guest::INPUTS)
    {
        println!("cargo:rerun-if-changed={path}");
    }
    let required = env::var_os("CARGO_FEATURE_BUNDLED_SANDBOX").is_some();
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    if let Some((path, pin)) = release_guest::selection(required) {
        let image = release_guest::read_image(&path);
        release_guest::install(&out, &image, &release_guest::sources(), Some(&pin));
        return;
    }
    let target = "wasm32-unknown-unknown";
    let compiler = env::var_os("RUSTC").unwrap();
    let installed = Command::new(compiler)
        .args(["--print", "target-libdir", "--target", target])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .is_some_and(|s| PathBuf::from(s.trim()).is_dir());
    if !installed || env::var_os("INK_SKIP_SANDBOX_BUILD").is_some() {
        assert!(!required, "bundled-sandbox requires the wasm32-unknown-unknown standard library and an enabled guest build");
        return;
    }
    let inputs = release_guest::sources();
    let build = out.join("guest");
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let flags = remap::flags(Some(&root), Some(&out)).expect("remap sandbox compiler paths");
    let status = Command::new(env::var_os("CARGO").unwrap())
        .args([
            "build",
            "--locked",
            "--offline",
            "--manifest-path",
            "sandbox/guest/Cargo.toml",
            "--release",
            "--target",
            target,
            "--target-dir",
        ])
        .arg(&build)
        // Keep outer target flags out of the trusted Wasm build.
        .env("CARGO_ENCODED_RUSTFLAGS", flags.join("\x1f"))
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_BUILD_TARGET")
        .status()
        .expect("launch the trusted Ink guest build");
    assert!(
        status.success(),
        "failed to build the import-free sandbox guest"
    );
    let image =
        release_guest::read_image(&build.join(target).join("release/ink_sandbox_guest.wasm"));
    assert_eq!(
        inputs,
        release_guest::sources(),
        "guest sources changed during compilation"
    );
    release_guest::install(&out, &image, &inputs, None);
}
