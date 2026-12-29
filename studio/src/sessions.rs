//! Where the sessions are: in this process. After a restart everybody logs in again.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tower_sessions::cookie::time::OffsetDateTime;
use tower_sessions::session::{Id, Record};
use tower_sessions::session_store::{Result, SessionStore};

#[derive(Clone, Debug, Default)]
pub(crate) struct Sessions(Arc<Mutex<HashMap<Id, Record>>>);

impl Sessions {
    /// Those that are not over.
    fn now(&self) -> MutexGuard<'_, HashMap<Id, Record>> {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let now = OffsetDateTime::now_utc();
        all.retain(|_, record| record.expiry_date > now);
        all
    }
}

#[async_trait::async_trait]
impl SessionStore for Sessions {
    async fn create(&self, record: &mut Record) -> Result<()> {
        let mut all = self.now();
        while all.contains_key(&record.id) {
            record.id = Id::default();
        }
        all.insert(record.id, record.clone());
        Ok(())
    }

    /// Only if it is still there: a request that began before its owner has logged out does
    /// not bring it back.
    async fn save(&self, record: &Record) -> Result<()> {
        if let Some(kept) = self.now().get_mut(&record.id) {
            *kept = record.clone();
        }
        Ok(())
    }

    async fn load(&self, id: &Id) -> Result<Option<Record>> {
        Ok(self.now().get(id).cloned())
    }

    async fn delete(&self, id: &Id) -> Result<()> {
        self.now().remove(id);
        Ok(())
    }
}
