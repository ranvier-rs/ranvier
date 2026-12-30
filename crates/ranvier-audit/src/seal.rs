//! What proves that entries are as they were.
//!
//! The digest of a seal is that of the digests of its entries, in their order. The code of a
//! seal (HMAC) is about that digest, everything else in it, and the code of the one before.

use crate::entry::Recorded;
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fmt;
use std::fmt::Write as _;

/// How the digest and the code are made.
const FORM: u8 = 1;

/// The keys that seals are made with. Whoever has one can make seals: keep them where
/// whoever administers the database cannot read them.
#[derive(Clone)]
pub struct Keys {
    current: String,
    keys: HashMap<String, [u8; 32]>,
}

impl fmt::Debug for Keys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.keys.keys()).finish()
    }
}

impl Keys {
    /// With the key for new seals, 32 random bytes, and its name.
    pub fn new(name: impl Into<String>, key: [u8; 32]) -> Self {
        let current = name.into();
        Self {
            keys: HashMap::from([(current.clone(), key)]),
            current,
        }
    }

    /// Another key that seals were made with before.
    #[must_use]
    pub fn with(mut self, name: impl Into<String>, key: [u8; 32]) -> Self {
        // Never in the place of the one for new seals.
        self.keys.entry(name.into()).or_insert(key);
        self
    }

    fn code(&self, seal: &Seal) -> Option<Hmac<Sha256>> {
        let key = self.keys.get(&seal.key)?;
        let mut code = Hmac::new_from_slice(key).expect("a key can have any length");
        let form = (
            (FORM, seal.number, seal.at),
            (seal.first_at, seal.last_at, seal.count),
            (&seal.digest, &seal.previous, &seal.key),
        );
        code.update(&serde_json::to_vec(&form).expect("texts and numbers are JSON"));
        Some(code)
    }

    /// Seals these entries, which are not none, after the seal before.
    pub(crate) fn seal(&self, before: Option<&Seal>, at: i64, entries: &[Recorded]) -> Seal {
        let times = entries.iter().map(|entry| entry.at);
        let mut seal = Seal {
            number: before.map_or(1, |before| before.number + 1),
            at,
            first_at: times.clone().min().unwrap_or(at),
            last_at: times.max().unwrap_or(at),
            count: i32::try_from(entries.len()).expect("a seal has fewer entries"),
            digest: digest(entries),
            previous: before.map(|before| before.mac.clone()).unwrap_or_default(),
            key: self.current.clone(),
            mac: String::new(),
        };
        let code = self.code(&seal).expect("the key is there");
        seal.mac = hex(&code.finalize().into_bytes());
        seal
    }

    /// Why the seal was not made with one of these keys, or was changed.
    pub(crate) fn check(&self, seal: &Seal) -> Result<(), &'static str> {
        let code = self.code(seal).ok_or("its key is not there")?;
        let said = unhex(&seal.mac).ok_or("its code is not one")?;
        // In a time that says nothing about where they differ.
        code.verify_slice(&said)
            .map_err(|_| "it was changed, or made with another key")
    }

    /// The code that says that the entries of this seal are in a file.
    fn in_file(&self, seal: &Seal) -> Option<Hmac<Sha256>> {
        let mut code = self.code(seal)?;
        code.update(b"in a file");
        Some(code)
    }

    /// Nothing if the key is not there.
    pub(crate) fn archive(&self, seal: &Seal) -> Option<String> {
        let code = self.in_file(seal)?;
        Some(hex(&code.finalize().into_bytes()))
    }

    /// Whether that was said by somebody with the key.
    pub(crate) fn is_archived(&self, seal: &Seal, said: &str) -> bool {
        let said = unhex(said).zip(self.in_file(seal));
        said.is_some_and(|(said, code)| code.verify_slice(&said).is_ok())
    }

    /// Checks a file of [`Log::archive`](crate::Log::archive), without the database.
    ///
    /// It says that the file is as it was. That none is missing is what the
    /// [`Seal::previous`] of the next one is for: it is the [`Seal::mac`] of this one.
    ///
    /// # Errors
    ///
    /// Why it is not.
    pub fn check_file(&self, content: &[u8]) -> Result<Seal, Broken> {
        let broken = |seal, why: &str| Broken {
            seal,
            why: why.to_owned(),
        };
        let mut lines = content.split(|byte| *byte == b'\n');
        let first = lines.next().unwrap_or_default();
        let seal: Seal = serde_json::from_slice(first)
            .map_err(|_| broken(None, "it does not begin with a seal"))?;
        let number = Some(seal.number);
        self.check(&seal).map_err(|why| broken(number, why))?;
        let lines = lines.filter(|line| !line.is_empty());
        let entries: Result<Vec<Recorded>, _> = lines.map(serde_json::from_slice).collect();
        let entries = entries.map_err(|_| broken(number, "a line is no entry"))?;
        seal.fits(&entries).map_err(|why| broken(number, why))?;
        Ok(seal)
    }
}

/// What proves that some entries are as they were, and that the seals before it are.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Seal {
    /// Its number, from 1 without a gap.
    pub number: i64,
    /// When it was made, in microseconds since 1970.
    pub at: i64,
    /// When the first of its entries was written.
    pub first_at: i64,
    /// When the last of its entries was written.
    pub last_at: i64,
    /// How many entries it has.
    pub count: i32,
    /// The digest of the entries.
    pub digest: String,
    /// The code of the seal before. Empty for the first one.
    pub previous: String,
    /// The name of the key it was made with.
    pub key: String,
    /// Its code: nobody can make it without the key.
    pub mac: String,
}

impl Seal {
    /// Why these are not its entries.
    pub(crate) fn fits(&self, entries: &[Recorded]) -> Result<(), &'static str> {
        if usize::try_from(self.count) != Ok(entries.len()) {
            Err("there are not as many entries as it was made for")
        } else if digest(entries) != self.digest {
            Err("an entry was changed")
        } else {
            Ok(())
        }
    }

    /// The seal and its entries as a file: a JSON a line.
    pub(crate) fn file(&self, entries: &[Recorded]) -> Vec<u8> {
        let mut file = serde_json::to_vec(self).expect("a seal is JSON");
        for entry in entries {
            file.push(b'\n');
            file.extend(serde_json::to_vec(entry).expect("an entry is JSON"));
        }
        file.push(b'\n');
        file
    }
}

/// What is not as it was.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Broken {
    /// The number of the seal, if there is one.
    pub seal: Option<i64>,
    /// What is wrong.
    pub why: String,
}

impl fmt::Display for Broken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.seal {
            Some(seal) => write!(f, "seal {seal}: {}", self.why),
            None => f.write_str(&self.why),
        }
    }
}

impl std::error::Error for Broken {}

fn digest(entries: &[Recorded]) -> String {
    let mut all = Sha256::new();
    for entry in entries {
        all.update(Sha256::digest(entry.form()));
    }
    hex(&all.finalize())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        _ = write!(text, "{byte:02x}");
        text
    })
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes().chunks(2).map(|two| {
        let two = std::str::from_utf8(two).ok()?;
        u8::from_str_radix(two, 16).ok()
    });
    bytes.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 0.60 writes this. It proves something for years, so that every version has to come to
    /// the same codes. They were made with the HMAC of Python.
    #[test]
    fn aud_010_a_file_of_a_version_before() {
        let first = r#"{"number":2,"at":1767052800000009,"first_at":1767052800000001,"last_at":1767052800000002,"count":2,"digest":"2b39d2ca2cbca46bbba0a491a93d78b5502d830c5f477b2b8a66585a7a47ffe7","previous":"abababababababababababababababababababababababababababababababab","key":"2027","mac":"b68e416b92fec0c163ad840f5dfd44bb629761bd86cae121cb9b0d7c5ed82d2f"}"#;
        let entries = r#"{"id":4,"at":1767052800000001,"what":"user.role.grant","target":"user/lee","subject":"kim","via":"web","agent":true,"tenant":"t","reason":"on \"call\"","outcome":"done","request":"r-1","detail":"{\"role\":\"한\"}","seal":2}
{"id":6,"at":1767052800000002,"what":"login","target":null,"subject":"lee","via":null,"agent":false,"tenant":null,"reason":null,"outcome":null,"request":null,"detail":null,"seal":2}"#;
        let keys = Keys::new("2028", [8; 32]).with("2027", [7; 32]);
        let file = format!("{first}\n{entries}\n");
        let seal = keys.check_file(file.as_bytes()).unwrap();
        assert_eq!((seal.number, seal.count), (2, 2));
        let archived = "cc06592c93c4f7e04bf95845cafeb70229023993da0eb91acd602488713e6ed3";
        assert_eq!(keys.archive(&seal).unwrap(), archived);
        // What is written now is the same, letter by letter.
        let entries: Vec<Recorded> = entries
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let mut before = seal.clone();
        (before.number, before.mac) = (1, "ab".repeat(32));
        let again = Keys::new("2027", [7; 32]).seal(Some(&before), 1_767_052_800_000_009, &entries);
        assert_eq!(String::from_utf8(again.file(&entries)).unwrap(), file);
    }
}
