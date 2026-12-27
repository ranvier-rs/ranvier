//! The finished document, and the file it is kept in.

use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// An OpenAPI 3.1 document.
///
/// Commit it as a file and let a test compare the two, so that a change of the
/// API shows up in review and clients are never generated from an old contract:
///
/// ```rust,no_run
/// # fn document() -> ranvier_openapi::OpenApiDocument { unimplemented!() }
/// #[test]
/// fn openapi_file_is_current() {
///     let document = document();
///     if std::env::var_os("UPDATE_OPENAPI").is_some() {
///         document.write_file("openapi.json").unwrap();
///     }
///     document.check_file("openapi.json").unwrap();
/// }
/// ```
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct OpenApiDocument(pub(crate) Value);

/// Why the file does not hold the document.
#[derive(Debug)]
#[non_exhaustive]
pub enum DocumentFileError {
    Io(PathBuf, std::io::Error),
    NotJson(PathBuf, serde_json::Error),
    /// Where the file differs, as JSON pointers. Long lists are cut.
    Outdated(PathBuf, Vec<String>),
}

impl std::fmt::Display for DocumentFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(path, error) => write!(f, "{}: {error}", path.display()),
            Self::NotJson(path, error) => write!(f, "{}: not JSON: {error}", path.display()),
            Self::Outdated(path, places) => write!(
                f,
                "{} is not the current API document; it differs at {}",
                path.display(),
                places.join(", ")
            ),
        }
    }
}

impl std::error::Error for DocumentFileError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(_, error) => Some(error),
            Self::NotJson(_, error) => Some(error),
            Self::Outdated(..) => None,
        }
    }
}

const REPORTED_DIFFERENCES: usize = 10;

impl OpenApiDocument {
    pub fn as_value(&self) -> &Value {
        &self.0
    }

    pub fn into_value(self) -> Value {
        self.0
    }

    /// Indented JSON with a line break at the end.
    pub fn to_json(&self) -> String {
        format!("{:#}\n", self.0)
    }

    pub fn write_file(&self, path: impl AsRef<Path>) -> Result<(), DocumentFileError> {
        let path = path.as_ref();
        std::fs::write(path, self.to_json())
            .map_err(|error| DocumentFileError::Io(path.to_path_buf(), error))
    }

    /// Whether the file holds this document. Formatting and line ends do not
    /// matter.
    pub fn check_file(&self, path: impl AsRef<Path>) -> Result<(), DocumentFileError> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path)
            .map_err(|error| DocumentFileError::Io(path.to_path_buf(), error))?;
        let saved: Value = serde_json::from_str(&text)
            .map_err(|error| DocumentFileError::NotJson(path.to_path_buf(), error))?;
        let mut places = Vec::new();
        differences(&saved, &self.0, "", &mut places);
        if places.is_empty() {
            Ok(())
        } else {
            Err(DocumentFileError::Outdated(path.to_path_buf(), places))
        }
    }
}

fn differences(saved: &Value, current: &Value, at: &str, places: &mut Vec<String>) {
    if places.len() >= REPORTED_DIFFERENCES || saved == current {
        return;
    }
    let (Value::Object(saved), Value::Object(current)) = (saved, current) else {
        places.push(if at.is_empty() { "/" } else { at }.to_string());
        return;
    };
    let added = current.keys().filter(|key| !saved.contains_key(*key));
    for key in saved.keys().chain(added) {
        let at = format!("{at}/{}", key.replace('~', "~0").replace('/', "~1"));
        match (saved.get(key), current.get(key)) {
            (Some(saved), Some(current)) => differences(saved, current, &at, places),
            _ if places.len() < REPORTED_DIFFERENCES => places.push(at),
            _ => return,
        }
    }
}
