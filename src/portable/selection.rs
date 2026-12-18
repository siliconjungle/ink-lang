//! A pinned, host-selected subset of a fully verified data pack.
use super::{Document, Opened, Store};
use crate::package_registry::{
    data::{Item, Profile, VerifiedData},
    AdmissionWindow, Client, Receipt,
};
use ink_core::LangResult;
use std::sync::atomic::{AtomicU64, Ordering};

/// The receipt covers the complete data pack. The document and items include
/// just the roots chosen by the destination and their transitive links.
/// Public fields from an earlier receipt cannot reconstruct this authority.
pub struct SignedSelection {
    data: VerifiedData,
    pub(super) authority: AdmissionWindow,
    observed: AtomicU64,
}

impl SignedSelection {
    /// Use a host-controlled profile and pin. Every item in the original pack
    /// must pass admission, even when selecting a single root.
    pub fn open<'a>(
        client: &Client<'_>,
        profile: &Profile,
        bytes: &[u8],
        sha256: &str,
        roots: impl IntoIterator<Item = &'a str>,
    ) -> LangResult<Self> {
        let authority = client.window();
        let observed = AtomicU64::new(authority.current()?);
        let mut data = client.load_data(profile, bytes, Some(sha256))?;
        data.document = data.document.select(roots)?;
        if data.document.entries.is_empty() {
            return Err("empty signed selection".into());
        }
        data.items
            .retain(|i| data.document.entries.contains_key(&i.key));
        let selected = Self {
            data,
            authority,
            observed,
        };
        selected.check()?;
        Ok(selected)
    }

    pub fn document(&self) -> &Document {
        &self.data.document
    }
    pub fn items(&self) -> &[Item] {
        &self.data.items
    }
    pub fn receipt(&self) -> &Receipt {
        &self.data.receipt
    }
    pub(super) fn check(&self) -> LangResult<()> {
        let now = self.authority.current()?;
        if now < self.observed.fetch_max(now, Ordering::Relaxed) {
            return Err("registry clock moved backwards during transfer".into());
        }
        Ok(())
    }

    /// Data-only admission. Review application invariants before publication.
    /// Use [super::isolated::Session::import_signed] for supervised conversions.
    pub fn install(
        &self,
        store: &Store,
        review: impl FnOnce(&Document) -> LangResult<()>,
    ) -> LangResult<Opened> {
        self.check()?;
        let saved = store.open()?;
        let next = saved.propose(saved.document.combine(self.document())?)?;
        self.check()?;
        review(&next)?;
        store.commit_guarded(&saved, &next, true, || {
            let guard = self.authority.lock_checkpoints(None)?;
            self.check()?;
            Ok(guard)
        })
    }
}
