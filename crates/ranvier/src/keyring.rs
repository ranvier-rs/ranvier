//! Encryption with keys that are in the process.

use crate::codec::{Cipher, Codec, KeyError, KeyFuture, NewExecution, Place};
use aes_gcm::aead::{Aead, Generate, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use hkdf::Hkdf;
use sha2::Sha256;
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

/// The first byte of what is sealed: how it was made.
const FORM: u8 = 1;
const NONCE: usize = 12;

type Choose = dyn Fn(&NewExecution<'_>) -> String + Send + Sync;

/// Encrypts with AES-256-GCM and keys of the application. Every execution has a
/// key of its own, which comes from one of these.
///
/// ```
/// # use ranvier::{Keyring, MemoryStore};
/// # let (old, new) = ([1; 32], [2; 32]);
/// // New executions use the first key. Executions that were started with the
/// // other one go on with that.
/// let keys = Keyring::new("2027", new).with("2026", old);
/// let store = MemoryStore::new().codec(keys);
/// ```
///
/// A key is 32 random bytes. An execution whose key is not there any more waits
/// for a person: to forget a key is a way to delete all values it was used for,
/// wherever they were copied to.
#[derive(Clone)]
pub struct Keyring {
    choose: Arc<Choose>,
    keys: HashMap<String, Arc<Key>>,
}

struct Key(Hkdf<Sha256>);

impl fmt::Debug for Keyring {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.keys.keys()).finish()
    }
}

impl Keyring {
    /// With the key for new executions, and its name.
    pub fn new(name: impl Into<String>, key: [u8; 32]) -> Self {
        let name = name.into();
        let chosen = name.clone();
        let keys = Self {
            choose: Arc::new(move |_| chosen.clone()),
            keys: HashMap::new(),
        };
        keys.with(name, key)
    }

    /// Another key: one that was used for new executions before, or that
    /// [`chosen_by`](Self::chosen_by) can give.
    #[must_use]
    pub fn with(mut self, name: impl Into<String>, key: [u8; 32]) -> Self {
        let key = Key(Hkdf::new(None, &key));
        self.keys.insert(name.into(), Arc::new(key));
        self
    }

    /// Which key a new execution gets, by its name: one for each tenant, for
    /// example. Without a key of this name it does not start.
    #[must_use]
    pub fn chosen_by(
        self,
        choose: impl Fn(&NewExecution<'_>) -> String + Send + Sync + 'static,
    ) -> Self {
        Self {
            choose: Arc::new(choose),
            ..self
        }
    }
}

impl Codec for Keyring {
    fn choose<'a>(&'a self, new: &'a NewExecution<'a>) -> KeyFuture<'a, String> {
        Box::pin(std::future::ready(Ok((self.choose)(new))))
    }

    fn load<'a>(&'a self, key: &'a str) -> KeyFuture<'a, Arc<dyn Cipher>> {
        let key = self.keys.get(key).cloned();
        let key = key.map(|key| key as Arc<dyn Cipher>);
        Box::pin(std::future::ready(key.ok_or(KeyError::Erased)))
    }
}

impl Key {
    /// With a random nonce one key must not seal more than 2^32 values. That is
    /// far away for one execution, and not for a store that has one key for
    /// years.
    fn of_execution(&self, place: &Place) -> Aes256Gcm {
        let mut key = [0; 32];
        let info = [b"ranvier 1 ", place.execution().as_bytes()].concat();
        self.0
            .expand(&info, &mut key)
            .expect("32 bytes are not many");
        Aes256Gcm::new(&key.into())
    }
}

impl Cipher for Key {
    fn seal(&self, place: &Place, value: &[u8]) -> Vec<u8> {
        let nonce = Nonce::generate();
        let value = Payload {
            msg: value,
            aad: place.as_bytes(),
        };
        let sealed = self.of_execution(place).encrypt(&nonce, value);
        let sealed = sealed.expect("a value is shorter than 64 GiB");
        [&[FORM], &nonce[..], &sealed].concat()
    }

    fn open(&self, place: &Place, sealed: &[u8]) -> Option<Vec<u8>> {
        let sealed = sealed.strip_prefix(&[FORM])?;
        let (nonce, sealed) = sealed.split_first_chunk::<NONCE>()?;
        let sealed = Payload {
            msg: sealed,
            aad: place.as_bytes(),
        };
        self.of_execution(place)
            .decrypt(&(*nonce).into(), sealed)
            .ok()
    }
}
