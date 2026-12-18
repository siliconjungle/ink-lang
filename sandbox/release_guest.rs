//! Build-time only. A release pin comes from a trusted builder and binds the
//! exact executable to the corresponding guest source tree and library bytes.
//! No deployment path, pin selection or file reader enters the runtime.
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::Read,
    path::{Path, PathBuf},
};

#[path = "../src/standard.rs"]
mod catalog;

const MAX_IMAGE: u64 = 32 << 20;
pub const INPUTS: &[&str] = &[
    "core/src",
    "core/Cargo.toml",
    "src/modules.rs",
    "src/modules",
    "src/standard.rs",
    "src/packages",
    "src/sandbox/protocol.rs",
    "sandbox/guest/src",
    "sandbox/guest/Cargo.toml",
    "sandbox/guest/core/Cargo.toml",
    "sandbox/guest/Cargo.lock",
];

fn collect(path: &Path, paths: &mut Vec<String>) {
    if path.is_dir() {
        for entry in fs::read_dir(path).expect("guest source directory") {
            let entry = entry.expect("guest source path");
            let p = entry.path();
            if entry.file_type().unwrap().is_dir()
                || matches!(p.extension().and_then(|s| s.to_str()), Some("rs" | "ink"))
            {
                assert!(
                    !entry.file_type().unwrap().is_symlink(),
                    "unexpected guest source symlink"
                );
                collect(&p, paths);
            }
        }
    } else {
        let key = path
            .components()
            .map(|part| part.as_os_str().to_str().expect("UTF-8 guest source path"))
            .collect::<Vec<_>>()
            .join("/");
        paths.push(key);
    }
}

fn field(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}

pub fn sources() -> [u8; 32] {
    let mut paths = vec![];
    for name in INPUTS {
        collect(Path::new(name), &mut paths);
    }
    paths.sort();
    let mut hash = Sha256::new();
    hash.update(b"Ink trusted compiler inputs v1\0");
    for key in paths {
        field(&mut hash, key.as_bytes());
        field(&mut hash, &fs::read(key).expect("read guest source"));
    }
    // The same table used by the compiler. No proof database, index, caches
    // or unrelated optional libraries participate in the release identity.
    hash.update(b"\0standard\0");
    for (name, source) in catalog::STANDARD {
        field(&mut hash, name.as_bytes());
        field(&mut hash, source.as_bytes());
    }
    hash.finalize().into()
}

pub fn pin(sources: &[u8; 32], image: &[u8]) -> String {
    let mut hash = Sha256::new();
    hash.update(b"Ink trusted compiler release v1\0");
    hash.update(sources);
    field(&mut hash, image);
    format!("{:x}", hash.finalize())
}

pub fn read_image(path: &Path) -> Vec<u8> {
    let meta = fs::metadata(path).expect("read compiler guest metadata");
    assert!(
        meta.is_file() && (8..=MAX_IMAGE).contains(&meta.len()),
        "invalid compiler guest size or file type"
    );
    let mut image = Vec::with_capacity(meta.len() as usize);
    fs::File::open(path)
        .expect("open compiler guest")
        .take(MAX_IMAGE + 1)
        .read_to_end(&mut image)
        .expect("read compiler guest");
    assert!(
        image.len() as u64 == meta.len() && image.starts_with(b"\0asm\x01\0\0\0"),
        "invalid or changing compiler guest image"
    );
    image
}

/// Selected only by the trusted build environment. Never accept an image
/// paired with a digest supplied by an untrusted package or a mirror.
pub fn selection(required: bool) -> Option<(PathBuf, String)> {
    let path = env::var_os("INK_BUILD_GUEST_FILE");
    let pin = env::var_os("INK_BUILD_GUEST_PIN");
    match (path, pin) {
        (None, None) => None,
        (Some(path), Some(pin)) => {
            assert!(
                required,
                "a pinned guest requires the bundled-sandbox feature"
            );
            assert!(
                env::var_os("INK_SKIP_SANDBOX_BUILD").is_none(),
                "cannot pin a disabled compiler guest"
            );
            let path = PathBuf::from(path);
            let s = path.to_str().expect("UTF-8 path to the pinned guest");
            assert!(
                path.is_absolute() && !s.contains(['\r', '\n']),
                "absolute compiler guest path required"
            );
            let pin = pin.into_string().expect("UTF-8 compiler guest pin");
            assert!(
                pin.len() == 64
                    && pin
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
                "invalid compiler guest pin"
            );
            println!("cargo:rerun-if-changed={s}");
            Some((path, pin))
        }
        _ => panic!("supply both INK_BUILD_GUEST_FILE and INK_BUILD_GUEST_PIN"),
    }
}

pub fn install(out: &Path, image: &[u8], inputs: &[u8; 32], expected: Option<&str>) {
    let identity = pin(inputs, image);
    if let Some(expected) = expected {
        assert!(
            identity == expected,
            "compiler guest pin mismatch with source or image"
        );
    }
    fs::write(out.join("ink-guest.wasm"), image).expect("install trusted compiler guest");
    println!("cargo:rustc-env=INK_COMPILER_GUEST_PIN={identity}");
    println!(
        "cargo:rustc-env=INK_COMPILER_INPUTS_SHA256={:x}",
        sha2::digest::Output::<Sha256>::from(*inputs)
    );
    println!("cargo:rustc-cfg=ink_bundled_guest");
}
