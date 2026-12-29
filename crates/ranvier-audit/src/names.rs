//! The names of the tables.

use crate::AuditError;

/// What PostgreSQL would not cut off.
const LONGEST: usize = 63;
/// The longest of what follows a prefix.
const AFTER: usize = "_audit_subject".len();

/// Where the tables are: `shop` or `ops.shop`.
#[derive(Clone, Debug)]
pub(crate) struct Names {
    schema: Option<String>,
    prefix: String,
}

impl Names {
    /// Only plain names are taken: nothing in them can become SQL.
    pub(crate) fn read(text: &str) -> Result<Self, AuditError> {
        let (schema, prefix) = match text.split_once('.') {
            Some((schema, prefix)) => (Some(schema), prefix),
            None => (None, text),
        };
        let is_name = |name: &str, longest: usize| {
            let is_inside = |c: char| c == '_' || c.is_ascii_lowercase() || c.is_ascii_digit();
            !name.is_empty()
                && name.len() <= longest
                && name.chars().all(is_inside)
                && !name.starts_with(|c: char| c.is_ascii_digit())
        };
        if schema.is_some_and(|schema| !is_name(schema, LONGEST))
            || !is_name(prefix, LONGEST - AFTER)
        {
            return Err(AuditError::Prefix);
        }
        Ok(Self {
            schema: schema.map(ToOwned::to_owned),
            prefix: prefix.to_owned(),
        })
    }

    pub(crate) fn prefix(&self) -> &str {
        &self.prefix
    }

    /// Puts the names into a text with `{audit}` and `{seal}`.
    pub(crate) fn fill(&self, sql: &str) -> String {
        let schema = self.schema.as_ref().map(|schema| format!("\"{schema}\"."));
        let schema = schema.unwrap_or_default();
        let prefix = &self.prefix;
        // An index has the schema of its table and cannot name one.
        ["open", "place", "target", "subject"]
            .iter()
            .fold(sql.to_owned(), |sql, index| {
                let (of, is) = (
                    format!("{{audit_{index}}}"),
                    format!("\"{prefix}_audit_{index}\""),
                );
                sql.replace(&of, &is)
            })
            .replace("{audit}", &format!("{schema}\"{prefix}_audit\""))
            .replace("{seal}", &format!("{schema}\"{prefix}_audit_seal\""))
    }
}
