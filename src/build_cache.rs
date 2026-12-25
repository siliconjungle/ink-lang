//! An opt-in local cache of complete command results and generated sources.
//!
//! `INK_BUILD_CACHE=DIRECTORY` lets two exact command shapes return a stored
//! result when the compiler executable and every source file a load would
//! read are byte-for-byte what they were when the result was produced:
//!
//! * `ink check SOURCE.ink --json`
//! * `ink build SOURCE.ink --target javascript -o OUTPUT`
//!
//! Rust and application builds can reuse individual source emissions after
//! checking. They always run the rest of the command. The
//! directory is trusted exactly as the output directory is: whoever can write
//! it can already replace the generated program. An entry grants no proof,
//! selection or equality authority.
//! Outputs are stored deflated and are checked against their recorded lengths
//! and digests before use, which detects damage, not a deliberate edit. Any failure here falls back to the
//! ordinary command.
use crate::modules;
mod emission;
pub(crate) use emission::stage;
pub use emission::{rust_project, rust_source};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

const FORMAT: &str = "ink-build-cache-v2";
/// Names the cache directory. Unset or empty leaves every command unchanged.
pub const DIRECTORY: &str = "INK_BUILD_CACHE";
/// When non-empty, reports each cache decision on standard error.
pub const LOG: &str = "INK_BUILD_CACHE_LOG";
const SETTINGS_PREFIX: &str = "INK_BUILD_CACHE";
const PLAN_SUFFIX: &str = ".plan.json";

static APPLIED_RULES: AtomicUsize = AtomicUsize::new(0);

/// The one line a JavaScript build prints. Fresh and restored builds share it.
pub fn javascript_notice(out: &str, applied: usize) -> String {
    format!("wrote JavaScript module {out}; {applied} checked rule applications")
}

/// Called by the JavaScript build so a stored entry repeats its exact count.
pub fn record_applied_rules(count: usize) {
    APPLIED_RULES.store(count, Relaxed);
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Shape {
    CheckJson,
    BuildJavascript { out: String },
}

impl Shape {
    fn name(&self) -> &'static str {
        match self {
            Self::CheckJson => "check-json",
            Self::BuildJavascript { .. } => "build-javascript",
        }
    }
}

/// Recognise exactly the cached command lines. Anything else, including an
/// extra or repeated option, is not ours to answer.
fn shape(args: &[String]) -> Option<(Shape, &str)> {
    match args {
        [cmd, a, b] if cmd == "check" => {
            let source = match (a.as_str(), b.as_str()) {
                ("--json", "--json") => return None,
                ("--json", source) | (source, "--json") => source,
                _ => return None,
            };
            plain_source(source).map(|source| (Shape::CheckJson, source))
        }
        [cmd, source, rest @ ..] if cmd == "build" => {
            let out = match rest {
                [t, js, o, out] | [o, out, t, js]
                    if t == "--target" && js == "javascript" && o == "-o" =>
                {
                    out
                }
                _ => return None,
            };
            if out.is_empty() || out.starts_with('-') {
                return None;
            }
            plain_source(source).map(|source| (Shape::BuildJavascript { out: out.clone() }, source))
        }
        _ => None,
    }
}

/// A single `.ink` file. Package manifests and archives load differently.
fn plain_source(source: &str) -> Option<&str> {
    (!source.starts_with('-') && Path::new(source).extension().is_some_and(|e| e == "ink"))
        .then_some(source)
}

fn hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn is_digest(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn log(decision: &str, detail: &str) {
    if env::var_os(LOG).is_some_and(|v| !v.is_empty()) {
        eprintln!("ink build cache: {decision} {detail}");
    }
}

fn deflate(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut encoder = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(bytes).ok()?;
    encoder.finish().ok()
}

/// Recover exactly `length` bytes. A stream that holds more or fewer is damaged.
fn inflate(stored: &[u8], length: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(usize::try_from(length).ok()?.min(1 << 26));
    flate2::read::DeflateDecoder::new(stored)
        .take(length.checked_add(1)?)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 == length).then_some(bytes)
}

/// Replace `path` as one step so a reader never sees a partial file.
fn publish(path: &Path, bytes: &[u8]) -> Option<()> {
    let parent = path.parent()?;
    fs::create_dir_all(parent).ok()?;
    let temporary = parent.join(format!(
        ".tmp-{}-{}",
        std::process::id(),
        path.file_name()?.to_string_lossy()
    ));
    fs::write(&temporary, bytes).ok()?;
    if fs::rename(&temporary, path).is_err() {
        let _ = fs::remove_file(&temporary);
        return None;
    }
    Some(())
}

/// The digest of the running executable. Reading it on every command would
/// cost more than small builds do, so it is remembered against the file's
/// path, length, modification time and, on Unix, inode. A compiler replaced in
/// place without changing any of those is not noticed.
fn compiler_identity(root: &Path) -> Option<String> {
    let exe = fs::canonicalize(env::current_exe().ok()?).ok()?;
    let meta = fs::metadata(&exe).ok()?;
    let modified = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos();
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::MetadataExt;
        format!("{}:{}", meta.dev(), meta.ino())
    };
    #[cfg(not(unix))]
    let file = String::new();
    let stamp = hex(format!(
        "{FORMAT}\0{}\0{}\0{modified}\0{file}",
        exe.to_string_lossy(),
        meta.len()
    )
    .as_bytes());
    let memo = root.join("compilers").join(stamp);
    if let Ok(known) = fs::read_to_string(&memo) {
        if is_digest(&known) {
            return Some(known);
        }
    }
    let mut hasher = Sha256::new();
    let mut input = fs::File::open(&exe).ok()?;
    let mut buffer = vec![0u8; 1 << 16];
    loop {
        match input.read(&mut buffer).ok()? {
            0 => break,
            n => hasher.update(&buffer[..n]),
        }
    }
    let identity = format!("{:x}", hasher.finalize());
    let _ = publish(&memo, identity.as_bytes());
    Some(identity)
}

/// Everything a cached command's result can depend on. Module paths are part
/// of the key, so an entry is only ever reused for the same files in the same
/// places.
fn key(compiler: &str, shape: &Shape, source: &str) -> Option<String> {
    let inputs = modules::source_inputs(source).ok()?;
    let mut hasher = Sha256::new();
    let mut field = |bytes: &[u8]| {
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    };
    field(FORMAT.as_bytes());
    field(compiler.as_bytes());
    field(shape.name().as_bytes());
    field(source.as_bytes());
    field(&(inputs.len() as u64).to_le_bytes());
    for input in &inputs {
        field(input.path.to_string_lossy().as_bytes());
        field(input.sha256.as_bytes());
    }
    let settings = settings();
    field(&(settings.len() as u64).to_le_bytes());
    for (name, value) in &settings {
        field(name.as_bytes());
        field(value.as_bytes());
    }
    Some(format!("{:x}", hasher.finalize()))
}

fn settings() -> Vec<(String, String)> {
    let mut settings: Vec<(String, String)> = env::vars_os()
        .map(|(name, value)| {
            (
                name.to_string_lossy().into_owned(),
                value.to_string_lossy().into_owned(),
            )
        })
        .filter(|(name, _)| name.starts_with("INK_") && !name.starts_with(SETTINGS_PREFIX))
        .collect();
    settings.sort();
    settings
}

/// One cached command line, bound to the inputs it had when opened.
pub struct Request {
    root: PathBuf,
    compiler: String,
    shape: Shape,
    source: String,
    key: String,
}

impl Request {
    /// `None` when caching is off, the command is not a cached shape, or its
    /// inputs cannot be read. The ordinary command then reports any error.
    pub fn open(args: &[String]) -> Option<Self> {
        let root = PathBuf::from(env::var_os(DIRECTORY).filter(|v| !v.is_empty())?);
        let (shape, source) = shape(args)?;
        let compiler = compiler_identity(&root)?;
        let key = key(&compiler, &shape, source)?;
        Some(Self {
            root,
            compiler,
            shape,
            source: source.to_owned(),
            key,
        })
    }

    fn entries(&self) -> PathBuf {
        self.root.join("v2")
    }

    fn entry(&self) -> PathBuf {
        self.entries().join(&self.key[..2]).join(&self.key)
    }

    fn outputs(&self) -> Vec<(&'static str, PathBuf)> {
        match &self.shape {
            Shape::CheckJson => vec![],
            Shape::BuildJavascript { out } => vec![
                ("", PathBuf::from(out)),
                (PLAN_SUFFIX, PathBuf::from(format!("{out}{PLAN_SUFFIX}"))),
            ],
        }
    }

    /// Write the stored outputs and return the standard output to repeat, or
    /// `None` to run the command. A damaged entry is removed.
    pub fn restore(&self) -> Option<String> {
        let entry = self.entry();
        let Ok(bytes) = fs::read(entry.join("manifest.json")) else {
            log("miss", &self.key);
            return None;
        };
        let restored = self.read(&entry, &bytes);
        if restored.is_none() {
            log("damaged", &self.key);
            let _ = fs::remove_dir_all(&entry);
        }
        let (blobs, stdout) = restored?;
        for ((_, path), blob) in self.outputs().iter().zip(&blobs) {
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                fs::create_dir_all(parent).ok()?;
            }
            fs::write(path, blob).ok()?;
        }
        log("hit", &self.key);
        Some(match &self.shape {
            Shape::CheckJson => stdout,
            Shape::BuildJavascript { out } => {
                format!("{}\n", javascript_notice(out, stdout.parse().ok()?))
            }
        })
    }

    fn read(&self, entry: &Path, manifest: &[u8]) -> Option<(Vec<Vec<u8>>, String)> {
        let manifest: Value = serde_json::from_slice(manifest).ok()?;
        let outputs = self.outputs();
        let recorded = manifest["outputs"].as_array()?;
        if manifest["format"] != FORMAT
            || manifest["shape"] != self.shape.name()
            || manifest["key"] != self.key.as_str()
            || recorded.len() != outputs.len()
        {
            return None;
        }
        let mut blobs = Vec::with_capacity(outputs.len());
        for (index, ((suffix, _), record)) in outputs.iter().zip(recorded).enumerate() {
            let stored = fs::read(entry.join(index.to_string())).ok()?;
            let blob = inflate(&stored, record["bytes"].as_u64()?)?;
            if record["suffix"] != *suffix || record["sha256"] != hex(&blob).as_str() {
                return None;
            }
            blobs.push(blob);
        }
        let stdout = manifest["stdout"].as_str()?;
        if manifest["stdout_sha256"] != hex(stdout.as_bytes()).as_str() {
            return None;
        }
        Some((blobs, stdout.to_owned()))
    }

    /// Keep the result of the command that just succeeded. `stdout` is the
    /// exact text a check printed; a build records its rule count instead.
    pub fn store(&self, stdout: Option<&str>) {
        let decision = match self.try_store(stdout) {
            Some(()) => "stored",
            None => "not stored",
        };
        log(decision, &self.key);
    }

    fn try_store(&self, stdout: Option<&str>) -> Option<()> {
        // A source edited while the command ran would bind old inputs to a
        // newer result.
        if key(&self.compiler, &self.shape, &self.source)? != self.key {
            return None;
        }
        let stdout = match (&self.shape, stdout) {
            (Shape::CheckJson, Some(text)) => text.to_owned(),
            (Shape::BuildJavascript { .. }, None) => APPLIED_RULES.load(Relaxed).to_string(),
            _ => return None,
        };
        let entry = self.entry();
        let staging =
            self.entries()
                .join(format!(".tmp-{}-{}", std::process::id(), &self.key[..16]));
        let _ = fs::remove_dir_all(&staging);
        fs::create_dir_all(&staging).ok()?;
        let stored = (|| {
            let mut records = vec![];
            for (index, (suffix, path)) in self.outputs().iter().enumerate() {
                let blob = fs::read(path).ok()?;
                fs::write(staging.join(index.to_string()), deflate(&blob)?).ok()?;
                records.push(json!({"suffix":suffix,"sha256":hex(&blob),"bytes":blob.len()}));
            }
            let manifest = json!({"format":FORMAT,"shape":self.shape.name(),"key":self.key,
                "outputs":records,"stdout":stdout,"stdout_sha256":hex(stdout.as_bytes())});
            fs::write(
                staging.join("manifest.json"),
                serde_json::to_vec(&manifest).ok()?,
            )
            .ok()?;
            fs::create_dir_all(entry.parent()?).ok()?;
            // Another process may have stored the same key first. Its entry
            // has the same key, so either is correct.
            fs::rename(&staging, &entry).ok()
        })();
        if stored.is_none() {
            let _ = fs::remove_dir_all(&staging);
        }
        stored
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn only_the_two_exact_command_lines_are_cached() {
        let build = Shape::BuildJavascript {
            out: "o.mjs".into(),
        };
        for accepted in [
            &["build", "a.ink", "--target", "javascript", "-o", "o.mjs"][..],
            &["build", "a.ink", "-o", "o.mjs", "--target", "javascript"],
        ] {
            assert_eq!(shape(&args(accepted)), Some((build.clone(), "a.ink")));
        }
        for accepted in [
            &["check", "a.ink", "--json"][..],
            &["check", "--json", "a.ink"],
        ] {
            assert_eq!(shape(&args(accepted)), Some((Shape::CheckJson, "a.ink")));
        }
        for refused in [
            &["build", "a.ink", "--target", "rust", "-o", "o"][..],
            &[
                "build",
                "a.ink",
                "--target",
                "javascript",
                "-o",
                "o.mjs",
                "--source-map",
            ],
            &[
                "build",
                "a.ink",
                "--target",
                "javascript",
                "--optimise",
                "k",
            ],
            &[
                "build",
                "a.ink",
                "--target",
                "javascript",
                "-o",
                "--source-map",
            ],
            &[
                "build",
                "a.ink",
                "--target",
                "javascript",
                "--target",
                "javascript",
            ],
            &["build", "ink.json", "--target", "javascript", "-o", "o.mjs"],
            &["build", "a.inkpkg", "--target", "javascript", "-o", "o.mjs"],
            &["build", "--core", "--target", "javascript", "-o", "o.mjs"],
            &[
                "build-model",
                "a.ink",
                "--target",
                "javascript",
                "-o",
                "o.mjs",
            ],
            &["check", "a.ink"],
            &["check", "--json", "--json"],
            &["check", "a.ink", "--json", "b.ink"],
            &["check", "ink.json", "--json"],
            &["run", "a.ink", "--json"],
            &[],
        ] {
            assert_eq!(shape(&args(refused)), None, "{refused:?}");
        }
    }
}
