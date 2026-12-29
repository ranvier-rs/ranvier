//! What nobody outside is told.

use opentelemetry::KeyValue;

const HIDDEN: &str = "[REDACTED]";

/// What is not to leave the process, whatever the application adds to it.
const ALWAYS: [&str; 13] = [
    "password",
    "passwd",
    "secret",
    "token",
    "authorization",
    "cookie",
    "session",
    "api_key",
    "private_key",
    "credit_card",
    "ssn",
    "email",
    "phone",
];

/// A shorter one than this is only meant if it is a word of its own: `ssn` is not in
/// `class_name`, nor `pin` in `shipping`.
const SHORT: usize = 4;

/// Finds by its name what has to be hidden.
#[derive(Clone, Debug)]
pub(crate) struct Hide {
    /// Without what is between the words.
    parts: Vec<String>,
}

impl Hide {
    pub(crate) fn new(more: &[String]) -> Self {
        let all = ALWAYS.into_iter().chain(more.iter().map(String::as_str));
        let parts = all.map(|part| words(part).concat());
        Self {
            parts: parts.filter(|part| !part.is_empty()).collect(),
        }
    }

    /// Whether the value with this name is hidden, however the name is written.
    pub(crate) fn covers(&self, name: &str) -> bool {
        let words = words(name);
        let whole = words.concat();
        self.parts.iter().any(|part| match part.len() {
            ..SHORT => words.contains(part),
            _ => whole.contains(part),
        })
    }

    pub(crate) fn clean(&self, all: &mut [KeyValue]) {
        for one in all {
            if self.covers(one.key.as_str()) {
                *one = KeyValue::new(one.key.clone(), HIDDEN);
            }
        }
    }
}

/// `apiKey`, `API_KEY` and `api-key` are the same words.
fn words(name: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut was_small = false;
    for c in name.chars() {
        if !c.is_alphanumeric() || (was_small && c.is_uppercase()) {
            words.push(String::new());
        }
        was_small = c.is_lowercase() || c.is_numeric();
        if c.is_alphanumeric() {
            let word = words.last_mut().expect("there is always one");
            word.extend(c.to_lowercase());
        }
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn obs_004_a_name_is_found_however_it_is_written() {
        let hide = Hide::new(&["IBAN".to_owned(), "pin".to_owned(), "-".to_owned()]);
        for name in [
            "password",
            "user.password",
            "PASSWORD_HASH",
            "newPassword",
            "apiKey",
            "x-api-key",
            "http.request.header.authorization",
            "API_KEY",
            "ssn",
            "user_ssn",
            "customerSsn",
            "customer_iban",
            "card.pin",
        ] {
            assert!(hide.covers(name), "{name}");
        }
        for name in [
            "class_name",
            "shipping",
            "workflow",
            "key",
            "",
            "api",
            "발신",
        ] {
            assert!(!hide.covers(name), "{name}");
        }
    }
}
