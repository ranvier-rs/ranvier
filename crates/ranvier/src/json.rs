//! Values as they are in the journal.

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::DeserializeOwned};
use serde_json::value::RawValue;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

/// The code of a type can be that of the application, and can panic. Then the
/// value cannot be read or written: nothing else may stop because of it.
fn guarded<T>(run: impl FnOnce() -> serde_json::Result<T>) -> serde_json::Result<T> {
    let panicked = |_| Err(serde::de::Error::custom("the code of its type panicked"));
    catch_unwind(AssertUnwindSafe(run)).unwrap_or_else(panicked)
}

/// A JSON text. It is kept as it was written: numbers, the order of keys and
/// `\u0000` come back unchanged. Cheap to clone.
#[derive(Clone)]
pub(crate) struct Json(Arc<RawValue>);

impl Json {
    pub(crate) fn of<T: Serialize + ?Sized>(value: &T) -> serde_json::Result<Self> {
        guarded(|| serde_json::value::to_raw_value(value)).map(|raw| Self(raw.into()))
    }

    pub(crate) fn read<T: DeserializeOwned>(&self) -> serde_json::Result<T> {
        guarded(|| serde_json::from_str(self.text()))
    }

    pub(crate) fn text(&self) -> &str {
        self.0.get()
    }

    pub(crate) fn null() -> Self {
        Self(RawValue::NULL.to_owned().into())
    }

    /// The items as one list. A tuple of Rust is a list too.
    pub(crate) fn list(items: impl IntoIterator<Item = Self>) -> Self {
        let mut text = String::from("[");
        for (index, item) in items.into_iter().enumerate() {
            if index > 0 {
                text.push(',');
            }
            text.push_str(item.text());
        }
        text.push(']');
        Self::trusted(text)
    }

    /// `{"key": self}`, the way serde writes a variant of an enum.
    pub(crate) fn tagged(&self, key: &str) -> Self {
        Self::trusted(format!("{{\"{key}\":{}}}", self.text()))
    }

    /// The items of a list, or nothing if this is no list.
    pub(crate) fn items(&self) -> Option<Vec<Self>> {
        self.read::<Vec<Self>>().ok()
    }

    /// Texts put together from JSON texts.
    fn trusted(text: String) -> Self {
        let raw = RawValue::from_string(text).expect("made of valid JSON");
        Self(raw.into())
    }
}

impl PartialEq for Json {
    fn eq(&self, other: &Self) -> bool {
        self.text() == other.text()
    }
}
impl Eq for Json {}

impl std::hash::Hash for Json {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.text().hash(state);
    }
}

/// Without the value: it may be personal, and a `Debug` ends in a log.
impl fmt::Debug for Json {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Json({} bytes)", self.text().len())
    }
}

impl Serialize for Json {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Json {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Box::<RawValue>::deserialize(deserializer).map(|raw| Self(raw.into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jrn_002_a_value_comes_back_as_it_was_written() {
        let text = r#"{"b":1.10,"a":123456789012345678901234567890,"z":"\u0000"}"#;
        let json: Json = serde_json::from_str(text).unwrap();
        assert_eq!(json.text(), text);
        assert_eq!(serde_json::to_string(&json).unwrap(), text);
    }

    #[test]
    fn a_list_is_what_serde_writes_for_a_tuple() {
        let parts = [Json::of(&1).unwrap(), Json::of("a").unwrap()];
        let list = Json::list(parts);
        assert_eq!(list, Json::of(&(1, "a")).unwrap());
        assert_eq!(list.items().unwrap().len(), 2);
        assert_eq!(Json::list([]).text(), "[]");
        assert!(Json::null().items().is_none());
        assert_ne!(Json::null(), Json::list([]));
        let refused: Result<u8, u8> = Err(3);
        assert_eq!(
            Json::of(&3).unwrap().tagged("Err"),
            Json::of(&refused).unwrap()
        );
    }

    #[test]
    fn a_value_is_not_in_the_debug_output() {
        let secret = Json::of("secret").unwrap();
        assert_eq!(format!("{secret:?}"), "Json(8 bytes)");
    }
}
