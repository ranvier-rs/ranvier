//! The finished document, and the file it is kept in.

use serde::Serialize;
use serde_json::Value;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

/// An OpenAPI 3.1 document.
///
/// Keep it as a file next to the code, and let a test compare the two. Then a
/// review shows what changes for clients, and no client is made of an old one:
///
/// ```no_run
/// # fn document() -> ranvier_openapi::Document { unimplemented!() }
/// #[test]
/// fn the_document_is_current() {
///     if std::env::var_os("UPDATE_OPENAPI").is_some() {
///         document().write_file("openapi.json").unwrap();
///     }
///     document().check_file("openapi.json").unwrap();
/// }
/// ```
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Document(pub(crate) Value);

/// Why a file does not hold the document.
#[derive(Debug)]
#[non_exhaustive]
pub enum FileError {
    /// It cannot be read or written.
    Io(PathBuf, io::Error),
    /// It is something else.
    NotJson(PathBuf, serde_json::Error),
    /// Where the two differ, as JSON pointers, but not more than ten.
    Outdated(PathBuf, Vec<String>),
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(path, error) => write!(f, "{}: {error}", path.display()),
            Self::NotJson(path, error) => write!(f, "{} is not JSON: {error}", path.display()),
            Self::Outdated(path, places) => write!(
                f,
                "{} is not the current document: they differ at {}",
                path.display(),
                places.join(", ")
            ),
        }
    }
}

impl std::error::Error for FileError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(_, error) => Some(error),
            Self::NotJson(_, error) => Some(error),
            Self::Outdated(..) => None,
        }
    }
}

const PLACES: usize = 10;

impl Document {
    /// The document, to look at or to change.
    pub fn value(&self) -> &Value {
        &self.0
    }

    /// Indented JSON with the end of a line at its end.
    pub fn to_json(&self) -> String {
        format!("{:#}\n", self.0)
    }

    /// Writes [`to_json`](Self::to_json) into a file.
    ///
    /// # Errors
    ///
    /// If it cannot be written.
    pub fn write_file(&self, path: impl AsRef<Path>) -> Result<(), FileError> {
        let path = path.as_ref();
        let written = std::fs::write(path, self.to_json());
        written.map_err(|error| FileError::Io(path.to_path_buf(), error))
    }

    /// Whether the file holds this document. How it is laid out does not matter.
    ///
    /// # Errors
    ///
    /// If it does not, and where the two differ.
    pub fn check_file(&self, path: impl AsRef<Path>) -> Result<(), FileError> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path)
            .map_err(|error| FileError::Io(path.to_path_buf(), error))?;
        let saved: Value = serde_json::from_str(&text)
            .map_err(|error| FileError::NotJson(path.to_path_buf(), error))?;
        let mut places = Vec::new();
        differences(&saved, &self.0, "", &mut places);
        match places.is_empty() {
            true => Ok(()),
            false => Err(FileError::Outdated(path.to_path_buf(), places)),
        }
    }
}

pub(crate) fn differences(saved: &Value, current: &Value, at: &str, places: &mut Vec<String>) {
    if places.len() >= PLACES || saved == current {
        return;
    }
    let (Value::Object(saved), Value::Object(current)) = (saved, current) else {
        places.push(if at.is_empty() { "/" } else { at }.to_owned());
        return;
    };
    let added = current.keys().filter(|key| !saved.contains_key(*key));
    for key in saved.keys().chain(added) {
        let at = format!("{at}/{}", key.replace('~', "~0").replace('/', "~1"));
        match (saved.get(key), current.get(key)) {
            (Some(saved), Some(current)) => differences(saved, current, &at, places),
            _ if places.len() < PLACES => places.push(at),
            _ => return,
        }
    }
}
