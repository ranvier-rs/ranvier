//! Journals in the memory of the process, for tests and trying things out.

use super::shelf::{Shelf, ShelfError, ShelfStore, ShelfTransaction};
use std::collections::BTreeMap;
use std::mem::take;
use std::ops::Bound::Excluded;
use std::sync::Arc;
use tokio::sync::{Mutex, OwnedMutexGuard};
use tokio::time::Instant;

/// Keeps journals in the memory of the process. It has the rules of the store
/// for PostgreSQL, so that a workflow without SQL can be tested with it, and
/// forgets everything with the process.
pub type MemoryStore = ShelfStore<MemoryShelf>;

/// The memory of the process as a [`Shelf`], for a [`MemoryStore`].
#[derive(Clone, Debug, Default)]
pub struct MemoryShelf(Arc<Mutex<BTreeMap<String, String>>>);

/// One of a [`MemoryShelf`]: there is only one at a time.
#[derive(Debug)]
pub struct MemoryTransaction {
    texts: OwnedMutexGuard<BTreeMap<String, String>>,
    /// What was there before.
    before: Vec<(String, Option<String>)>,
}

impl MemoryStore {
    /// An empty store.
    ///
    /// # Panics
    ///
    /// Outside of a Tokio runtime, if its clock is paused in tests.
    pub fn new() -> Self {
        Self::with_clock(MemoryShelf::default(), Some(Instant::now())).without_limit()
    }
}

impl Default for MemoryStore {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
impl MemoryShelf {
    pub(crate) async fn texts(&self) -> BTreeMap<String, String> {
        self.0.lock().await.clone()
    }

    pub(crate) fn with(texts: BTreeMap<String, String>) -> Self {
        Self(Arc::new(Mutex::new(texts)))
    }
}

impl Shelf for MemoryShelf {
    type Transaction = MemoryTransaction;

    async fn begin(&self, _: bool) -> Result<MemoryTransaction, ShelfError> {
        Ok(MemoryTransaction {
            texts: self.0.clone().lock_owned().await,
            before: Vec::new(),
        })
    }
}

impl ShelfTransaction for MemoryTransaction {
    async fn get(&mut self, name: &str) -> Result<Option<String>, ShelfError> {
        Ok(self.texts.get(name).cloned())
    }

    async fn range(
        &mut self,
        after: &str,
        before: &str,
        most: usize,
    ) -> Result<Vec<(String, String)>, ShelfError> {
        let range = (Excluded(after), Excluded(before));
        let found = self.texts.range::<str, _>(range).take(most);
        Ok(found
            .map(|(name, text)| (name.clone(), text.clone()))
            .collect())
    }

    async fn put(&mut self, name: &str, text: Option<&str>) -> Result<(), ShelfError> {
        let before = match text {
            Some(text) => self.texts.insert(name.to_owned(), text.to_owned()),
            None => self.texts.remove(name),
        };
        self.before.push((name.to_owned(), before));
        Ok(())
    }

    async fn commit(mut self) -> Result<(), ShelfError> {
        self.before.clear();
        Ok(())
    }
}

impl Drop for MemoryTransaction {
    fn drop(&mut self) {
        for (name, text) in take(&mut self.before).into_iter().rev() {
            match text {
                Some(text) => self.texts.insert(name, text),
                None => self.texts.remove(&name),
            };
        }
    }
}
