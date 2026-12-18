//! Save and trace destinations belong to the host. Prepare both before
//! replacing either one. Each rename is atomic, the pair is not.
use super::*;
use std::path::PathBuf;

pub(super) const TRACE_LIMIT: usize = 64 << 20;

pub(super) fn save_limit(isolated: bool) -> usize {
    if isolated {
        process::SAVE_LIMIT
    } else {
        96 << 20
    }
}

// The empty slot in the worker protocol means a new session. Never allow
// a damaged file to reset a session and overwrite its last checkpoint.
pub(super) fn resume(path: Option<&str>, isolated: bool) -> Result<Option<Vec<u8>>> {
    let Some(path) = path else {
        return Ok(None);
    };
    if !Path::new(path).try_exists().map_err(|e| e.to_string())? {
        return Ok(None);
    }
    let bytes = read(path, save_limit(isolated))?;
    if bytes.is_empty() {
        return Err("empty sandbox save".into());
    }
    Ok(Some(bytes))
}

// Resolve the containing directory even for new names, so "file" and
// "./file" always denote the same output. Existing outputs must be regular
// files in a directory under host control, never symlinks or devices.
fn destination(path: &str) -> Result<PathBuf> {
    let path = Path::new(path);
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let dir = fs::canonicalize(dir).map_err(|e| e.to_string())?;
    Ok(dir.join(path.file_name().ok_or("output file name")?))
}

pub(super) fn protect(
    args: &[String],
    access: &[String],
    state: Option<&str>,
    trace: Option<&str>,
) -> Result<()> {
    if let (Some(save), Some(record)) = (state, trace) {
        let (a, b) = (destination(save)?, destination(record)?);
        if a == b
            || (cfg!(any(windows, target_os = "macos"))
                && a.as_os_str().eq_ignore_ascii_case(b.as_os_str()))
        {
            return Err("save and recording must be separate files".into());
        }
    }
    for path in [state, trace].into_iter().flatten() {
        match fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.to_string()),
            Ok(f) if !f.is_file() => return Err("expected a regular sandbox output file".into()),
            Ok(_) => {}
        }
        let target = fs::canonicalize(path).map_err(|e| e.to_string())?;
        if args
            .iter()
            .chain(access)
            .filter_map(|s| fs::canonicalize(s).ok())
            .filter(|p| *p == target)
            .count()
            != 1
        {
            return Err("sandbox output conflicts with another host file".into());
        }
    }
    Ok(())
}

pub(super) struct Staged<'a> {
    path: &'a Path,
    temporary: Option<PathBuf>,
}

impl<'a> Staged<'a> {
    pub(super) fn new(path: &'a str, value: &impl Serialize, limit: usize) -> Result<Self> {
        let path = Path::new(path);
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
        let name = format!(".ink-{:032x}.tmp", u128::from_le_bytes(bytes));
        let tmp = path.with_file_name(name);
        let mut options = fs::File::options();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(&tmp).map_err(|e| e.to_string())?;
        let staged = Self {
            path,
            temporary: Some(tmp),
        };
        let mut file = std::io::BufWriter::new(file);
        serde_json::to_writer(&mut file, value).map_err(|e| e.to_string())?;
        file.write_all(b"\n").map_err(|e| e.to_string())?;
        let file = file.into_inner().map_err(|e| e.to_string())?;
        if file.metadata().map_err(|e| e.to_string())?.len() > limit as u64 {
            return Err("sandbox output exceeds host file limit".into());
        }
        file.sync_all().map_err(|e| e.to_string())?;
        Ok(staged)
    }

    pub(super) fn publish(mut self) -> Result<()> {
        fs::rename(
            self.temporary.as_ref().ok_or("empty staging path")?,
            self.path,
        )
        .map_err(|e| e.to_string())?;
        self.temporary = None;
        Ok(())
    }
}

impl Drop for Staged<'_> {
    fn drop(&mut self) {
        if let Some(tmp) = self.temporary.take() {
            let _ = fs::remove_file(tmp);
        }
    }
}
