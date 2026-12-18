//! Files belong to a trusted host. All cooperating writers take the same
//! advisory lock and compare a content receipt, including the revision.
use super::*;
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

static TEMP: AtomicU64 = AtomicU64::new(0);
#[derive(Clone, Debug)]
pub struct Opened {
    pub document: Document,
    pub recovered: bool,
    revision_token: Option<[u8; 32]>,
}
impl Opened {
    /// Show the exact next revision to the host, including when recovering
    /// an undamaged previous document. An unchanged healthy save is a no-op.
    pub(super) fn propose(&self, mut candidate: Document) -> LangResult<Document> {
        if self.recovered || candidate != self.document {
            candidate.revision = self
                .document
                .revision
                .checked_add(1)
                .ok_or("save revision exhausted")?;
        }
        Ok(candidate)
    }
}
#[derive(Clone, Debug)]
pub struct Store {
    path: PathBuf,
    previous: PathBuf,
    guard: PathBuf,
}
fn read(path: &Path) -> LangResult<Option<(Document, Vec<u8>)>> {
    if !path.try_exists().map_err(|e| e.to_string())? {
        return Ok(None);
    }
    let mut bytes = vec![];
    if !path
        .symlink_metadata()
        .map_err(|e| e.to_string())?
        .is_file()
    {
        return Err("expected regular save file".into());
    }
    File::open(path)
        .and_then(|f| f.take(MAX_DOCUMENT as u64 + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    Ok(Some((Document::decode(&bytes)?, bytes)))
}
fn replace(path: &Path, bytes: &[u8]) -> LangResult<()> {
    let stage = path.with_file_name(format!(
        ".ink-write-{}-{}",
        std::process::id(),
        TEMP.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = File::create_new(&stage).map_err(|e| e.to_string())?;
    let result = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::rename(&stage, path));
    if result.is_err() {
        let _ = fs::remove_file(stage);
    }
    result.map_err(|e| e.to_string())?;
    #[cfg(unix)]
    File::open(
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new(".")),
    )
    .and_then(|d| d.sync_all())
    .map_err(|e| format!("published, directory sync failed; reopen the store: {e}"))?;
    Ok(())
}
impl Store {
    pub fn new(path: impl AsRef<Path>) -> LangResult<Self> {
        let path = path.as_ref().to_owned();
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("save path requires a file name")?;
        Ok(Self {
            previous: path.with_file_name(format!("{name}.previous")),
            guard: path.with_file_name(format!("{name}.lock")),
            path,
        })
    }
    fn guard(&self) -> LangResult<File> {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&self.guard)
            .map_err(|e| e.to_string())?;
        file.try_lock().map_err(|e| format!("save is busy: {e}"))?;
        Ok(file)
    }
    fn current(&self) -> LangResult<Opened> {
        let opened = |(document, bytes): (Document, Vec<u8>), recovered| Opened {
            document,
            recovered,
            revision_token: Some(Sha256::digest(bytes).into()),
        };
        let failure = match read(&self.path) {
            Ok(Some(contents)) => return Ok(opened(contents, false)),
            Ok(None) => None,
            Err(e) => Some(e),
        };
        if let Some(contents) = read(&self.previous)? {
            return Ok(opened(contents, true));
        }
        if let Some(e) = failure {
            return Err(e);
        }
        Ok(Opened {
            document: Document::default(),
            recovered: false,
            revision_token: None,
        })
    }
    pub fn open(&self) -> LangResult<Opened> {
        let _guard = self.guard()?;
        self.current()
    }
    pub fn commit(&self, expected: &Opened, candidate: &Document) -> LangResult<Opened> {
        self.commit_guarded(expected, candidate, false, || Ok(()))
    }
    /// Acquire a cooperating authority guard only after checking for stale
    /// saves. Keep both locks until the accepted revision has been published.
    pub(super) fn commit_guarded<G>(
        &self,
        expected: &Opened,
        candidate: &Document,
        skip_unchanged: bool,
        authorize: impl FnOnce() -> LangResult<G>,
    ) -> LangResult<Opened> {
        let _guard = self.guard()?;
        let current = self.current()?;
        if current.revision_token != expected.revision_token
            || current.recovered != expected.recovered
        {
            return Err("stale portable save revision".into());
        }
        if skip_unchanged && !current.recovered && *candidate == current.document {
            let _admission = authorize()?;
            return Ok(current);
        }
        let mut next = candidate.clone();
        next.revision = current
            .document
            .revision
            .checked_add(1)
            .ok_or("save revision exhausted")?;
        let bytes = next.encode()?;
        Document::decode(&bytes)?;
        let _admission = authorize()?;
        if current.revision_token.is_some() && !current.recovered {
            replace(&self.previous, &current.document.encode()?)?;
        }
        replace(&self.path, &bytes)?;
        Ok(Opened {
            document: next,
            recovered: false,
            revision_token: Some(Sha256::digest(bytes).into()),
        })
    }
    pub fn upgrade(
        &self,
        catalog: &mut Catalog,
        destination: &Admission,
    ) -> LangResult<(Opened, Plan)> {
        let current = self.open()?;
        let (next, plan) = catalog.upgrade(&current.document, destination)?;
        if next == current.document && !current.recovered {
            return Ok((current, plan));
        }
        Ok((self.commit(&current, &next)?, plan))
    }
    /// Restore the last good bytes with a new monotonically increasing revision.
    pub fn rollback(&self, expected: &Opened) -> LangResult<Opened> {
        let (previous, _) = read(&self.previous)?.ok_or("no saved rollback point")?;
        self.commit(expected, &previous)
    }
}
