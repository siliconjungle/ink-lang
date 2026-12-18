//! Build only the trusted compiler guest. This never compiles a user package.
//! The guest workspace has its own lock using a subset of the root lock.
use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rustc-check-cfg=cfg(ink_bundled_guest)");
    println!("cargo:rerun-if-env-changed=INK_SKIP_SANDBOX_BUILD");
    for path in [
        "build.rs",
        "core/src",
        "src/modules.rs",
        "src/packages",
        "src/sandbox/protocol.rs",
        "sandbox/guest/src",
        "sandbox/guest/Cargo.toml",
        "sandbox/guest/Cargo.lock",
        "stdlib",
        "knowledge/libraries",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    let required = env::var_os("CARGO_FEATURE_BUNDLED_SANDBOX").is_some();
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
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let build = out.join("guest");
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
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_BUILD_TARGET")
        .status()
        .expect("launch the trusted Ink guest build");
    assert!(
        status.success(),
        "failed to build the import-free sandbox guest"
    );
    fs::copy(
        build.join(target).join("release/ink_sandbox_guest.wasm"),
        out.join("ink-guest.wasm"),
    )
    .unwrap();
    println!("cargo:rustc-cfg=ink_bundled_guest");
}
