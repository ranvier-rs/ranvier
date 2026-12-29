//! Values that only whoever has a key can read.

use crate::caller::Caller;
use crate::json::Json;
use crate::machine::record::{Record, Started};
use crate::store::{Loaded, Positions, Result, Store, StoreError};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use std::fmt;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

/// A key service that takes longer is taken for one that does not answer.
const LONGEST_LOOK: Duration = Duration::from_secs(10);

/// What a [`Codec`] gives, once it is there.
pub type KeyFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, KeyError>> + Send + 'a>>;

/// Where the keys for the values of executions come from. Give it to the store,
/// in every process: the input, the results and the answers of signals are
/// encrypted then before they are written.
///
/// An execution keeps the key it was started with, and so do the executions its
/// steps wait for. Names of workflows and steps, reasons, callers and times are
/// not encrypted.
#[cfg_attr(
    feature = "encrypt",
    doc = "[`Keyring`](crate::Keyring) is one with keys that are in the process."
)]
pub trait Codec: Send + Sync + 'static {
    /// The name of the key for a new execution. It is in the journal and not a
    /// secret. If a service gives every execution a key of its own, the name can
    /// be that key as the service has wrapped it.
    fn choose<'a>(&'a self, new: &'a NewExecution<'a>) -> KeyFuture<'a, String>;

    /// The key with this name. This may ask a service; it is not called for
    /// every value, and nothing is locked meanwhile.
    fn load<'a>(&'a self, key: &'a str) -> KeyFuture<'a, Arc<dyn Cipher>>;
}

/// Encrypts with one key. It does not wait for anything.
pub trait Cipher: Send + Sync + 'static {
    /// The value, so that it can only be [opened](Self::open) at the same place.
    fn seal(&self, place: &Place, value: &[u8]) -> Vec<u8>;

    /// The value again, or nothing if it was not sealed with this key at this
    /// place.
    fn open(&self, place: &Place, sealed: &[u8]) -> Option<Vec<u8>>;
}

/// An execution that is about to begin.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct NewExecution<'a> {
    /// Its id.
    pub id: &'a str,
    /// The name of its workflow.
    pub workflow: &'a str,
    /// Who starts it.
    pub caller: &'a Caller,
}

/// Why there is no key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum KeyError {
    /// There is no such key, or not any more. Whatever needs it waits for a
    /// person.
    Erased,
    /// Nobody can say at the moment. It is asked again.
    Unavailable,
}

/// Where a value is in the journals. A cipher has to authenticate it: a value
/// that somebody has copied to another place must not open there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    execution: Arc<str>,
    text: String,
}

impl Place {
    /// The same for all values of an execution, and random: from this and a key
    /// comes a key for the execution alone.
    pub fn execution(&self) -> &str {
        &self.execution
    }

    /// The place itself. No two values have the same one, except that a position
    /// is written again as it is.
    pub fn as_bytes(&self) -> &[u8] {
        self.text.as_bytes()
    }
}

/// The key of one execution.
#[derive(Clone)]
pub(crate) struct Seal {
    pub(crate) key: String,
    cipher: Arc<dyn Cipher>,
    execution: Arc<str>,
}

impl fmt::Debug for Seal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Seal({:?})", self.key)
    }
}

async fn ask<T>(key: &str, answer: KeyFuture<'_, T>) -> Result<T> {
    let answer = tokio::time::timeout(LONGEST_LOOK, answer).await;
    match answer.unwrap_or(Err(KeyError::Unavailable)) {
        Ok(answer) => Ok(answer),
        Err(KeyError::Erased) => Err(StoreError::Erased(key.to_owned())),
        Err(KeyError::Unavailable) => {
            tracing::warn!(key, "the codec does not answer");
            Err(StoreError::Unavailable)
        }
    }
}

impl Seal {
    /// The one for a new execution with this random key.
    pub(crate) async fn choose(
        codec: &dyn Codec,
        new: &NewExecution<'_>,
        execution: &str,
    ) -> Result<Self> {
        let key = ask("", codec.choose(new)).await?;
        Self::load(codec, key, execution).await
    }

    async fn load(codec: &dyn Codec, key: String, execution: &str) -> Result<Self> {
        Ok(Self {
            cipher: ask(&key, codec.load(&key)).await?,
            key,
            execution: execution.into(),
        })
    }

    /// The same key for an execution that a step waits for.
    pub(crate) fn of_child(&self, execution: &str) -> Self {
        Self {
            execution: execution.into(),
            ..self.clone()
        }
    }

    fn place(&self, number: u64, what: &str, step: &str, attempt: u32) -> Place {
        let parts = (&*self.execution, number, what, step, attempt);
        Place {
            execution: self.execution.clone(),
            text: serde_json::to_string(&parts).expect("texts and numbers"),
        }
    }

    fn close(&self, place: &Place, value: &Json) -> Json {
        let sealed = self.cipher.seal(place, value.text().as_bytes());
        Json::of(&STANDARD.encode(sealed)).expect("a text")
    }

    fn open(&self, place: &Place, value: &Json) -> Result<Json> {
        let sealed = value.read::<String>().ok();
        let sealed = sealed.and_then(|text| STANDARD.decode(text).ok());
        let opened = sealed.and_then(|sealed| self.cipher.open(place, &sealed));
        let opened = opened.and_then(|value| serde_json::from_slice(&value).ok());
        opened.ok_or_else(|| {
            let why = format!(
                "a value does not open with the key {:?} where it is",
                self.key
            );
            StoreError::Corrupt(why)
        })
    }

    /// Records that come after so many others.
    pub(crate) fn close_records(&self, after: u64, records: &mut [Record]) {
        for (number, record) in (after + 1..).zip(records) {
            for (what, step, value) in record.values() {
                *value = self.close(&self.place(number, what, &step, 0), value);
            }
        }
    }

    pub(crate) fn open_records(&self, after: u64, records: &mut [Record]) -> Result<()> {
        for (number, record) in (after + 1..).zip(records) {
            for (what, step, value) in record.values() {
                *value = self.open(&self.place(number, what, &step, 0), value)?;
            }
        }
        Ok(())
    }

    pub(crate) fn close_positions(&self, positions: &mut Positions) {
        for (step, position) in positions {
            let place = self.place(position.count, "position", step, position.attempt);
            position.value = self.close(&place, &position.value);
        }
    }

    pub(crate) fn open_positions(&self, positions: &mut Positions) -> Result<()> {
        for (step, position) in positions {
            let place = self.place(position.count, "position", step, position.attempt);
            position.value = self.open(&place, &position.value)?;
        }
        Ok(())
    }
}

/// Makes the values readable, if they are encrypted and are not readable yet.
/// Without `known` this asks for the key.
pub(crate) async fn open<S: Store>(
    store: &S,
    loaded: &mut Loaded,
    known: Option<&Seal>,
) -> Result<()> {
    let Some(Record::Started(Started {
        sealed_by: Some(name),
        key,
        ..
    })) = loaded.records.first()
    else {
        return Ok(());
    };
    if loaded.seal.is_some() {
        return Ok(());
    }
    let seal = match (known, &store.rules().codec) {
        (Some(seal), _) => seal.clone(),
        (None, Some(codec)) => Seal::load(&**codec, name.clone(), key).await?,
        (None, None) => return Err(StoreError::CodecRequired),
    };
    let (mut records, mut positions) = (loaded.records.clone(), loaded.head.positions.clone());
    seal.open_records(0, &mut records)?;
    seal.open_positions(&mut positions)?;
    (loaded.records, loaded.head.positions) = (records, positions);
    loaded.seal = Some(seal);
    Ok(())
}
