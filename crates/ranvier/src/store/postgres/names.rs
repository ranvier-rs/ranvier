//! The names of the tables.

use sha2::{Digest, Sha256};

/// The part of a name that PostgreSQL would not cut off.
const LONGEST: usize = 63;

const TABLES: [&str; 11] = [
    "execution",
    "execution_wake",
    "execution_runner",
    "execution_open",
    "execution_told",
    "execution_parent",
    "record",
    "plan",
    "runner",
    "schedule",
    "format",
];

/// Where the tables are: `app`, `ops.app`, or with quotes `"Ops".app`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Names {
    pub(super) schema: Option<String>,
    prefix: String,
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

impl Names {
    /// Only names are taken: nothing in a prefix can become SQL.
    pub(super) fn read(text: &str) -> Result<Self, String> {
        let mut rest = text;
        let mut parts = Vec::new();
        loop {
            let (part, after) = part(rest)?;
            if part.len() > LONGEST {
                return Err(format!("{part:?} is longer than {LONGEST} bytes"));
            }
            parts.push(part);
            match after.strip_prefix('.') {
                Some(after) => rest = after,
                None if after.is_empty() => break,
                None => return Err(format!("{after:?} is not a part of a name")),
            }
        }
        let prefix = parts.pop().unwrap_or_default();
        let schema = parts.pop();
        if !parts.is_empty() {
            return Err("it has more than a schema and a prefix".to_owned());
        }
        let longest = TABLES.iter().map(|table| prefix.len() + 1 + table.len());
        if longest.max().is_some_and(|length| length > LONGEST) {
            return Err(format!(
                "{prefix:?} makes names of more than {LONGEST} bytes"
            ));
        }
        Ok(Self { schema, prefix })
    }

    fn in_schema(&self, name: &str) -> String {
        match &self.schema {
            Some(schema) => format!("{}.{}", quoted(schema), quoted(name)),
            None => quoted(name),
        }
    }

    pub(super) fn table(&self, table: &str) -> String {
        self.in_schema(&format!("{}_{table}", self.prefix))
    }

    /// Puts the names into a text with `{table}`. What is put in is not looked
    /// at again: a name can have braces.
    pub(super) fn fill(&self, sql: &str) -> String {
        let mut filled = String::new();
        for (index, part) in sql.split('{').enumerate() {
            let known = part.split_once('}');
            match known.filter(|(table, _)| index > 0 && TABLES.contains(table)) {
                // An index has the schema of its table and cannot name one.
                Some((table, rest)) if table.starts_with("execution_") => {
                    filled.push_str(&quoted(&format!("{}_{table}", self.prefix)));
                    filled.push_str(rest);
                }
                Some((table, rest)) => {
                    filled.push_str(&self.table(table));
                    filled.push_str(rest);
                }
                None => {
                    filled.push_str(if index > 0 { "{" } else { "" });
                    filled.push_str(part);
                }
            }
        }
        filled
    }

    /// The lock that every start shares, and that a new mode has alone.
    pub(super) fn lock(&self) -> i64 {
        let hash: [u8; 32] = Sha256::digest(self.table("format")).into();
        i64::from_be_bytes(hash[..8].try_into().expect("8 bytes"))
    }

    /// The channel of the notifications.
    pub(super) fn channel(&self) -> String {
        let name = self.table("execution");
        let hash = Sha256::digest(name);
        format!("ranvier_{}", crate::machine::plan::hex(&hash[..12]))
    }
}

/// The first part of a name, and what follows it.
fn part(text: &str) -> Result<(String, &str), String> {
    if let Some(mut rest) = text.strip_prefix('"') {
        let mut name = String::new();
        loop {
            let end = rest.find('"').ok_or("a quote is not closed")?;
            name.push_str(&rest[..end]);
            rest = &rest[end + 1..];
            match rest.strip_prefix('"') {
                Some(after) => {
                    name.push('"');
                    rest = after;
                }
                None if name.is_empty() => return Err("a part of it is empty".to_owned()),
                None if name.contains('\0') => return Err("it contains a NUL".to_owned()),
                None => return Ok((name, rest)),
            }
        }
    }
    let is_inside = |c: char| c == '_' || c == '$' || c.is_ascii_alphanumeric();
    let end = text.find(|c| !is_inside(c)).unwrap_or(text.len());
    let name = &text[..end];
    if name.is_empty() {
        return Err("a part of it is empty".to_owned());
    }
    if name.starts_with(|c: char| c == '$' || c.is_ascii_digit()) {
        return Err(format!("{name:?} begins with a digit or a dollar"));
    }
    // As PostgreSQL reads it without quotes.
    Ok((name.to_ascii_lowercase(), &text[end..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nobody changes the tables that exist: a version that needs others has another format.
    #[test]
    fn jrn_008_the_tables_of_format_1() {
        use sha2::{Digest, Sha256};
        let hash = Sha256::digest(include_str!("schema.sql"));
        let hash: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(
            (super::super::FORMAT, &*hash),
            (
                1,
                "e3e5aa943ad9af4097e56c61002f9fe3e1602eb4ac5b7b754ad9f01e5544038c"
            )
        );
    }

    #[test]
    fn pgs_001_the_names_of_the_tables() {
        fn table(prefix: &str) -> Result<String, String> {
            Names::read(prefix).map(|names| names.table("record"))
        }
        assert_eq!(table("app"), Ok(r#""app_record""#.into()));
        assert_eq!(table("App"), Ok(r#""app_record""#.into()));
        assert_eq!(table("ops.app"), Ok(r#""ops"."app_record""#.into()));
        assert_eq!(table("a$1"), Ok(r#""a$1_record""#.into()));
        let odd = r#""a.""b; --".app"#;
        assert_eq!(table(odd), Ok(r#""a.""b; --"."app_record""#.into()));
        let bad = [
            "", ".app", "app.", "a.b.c", "a b", "a;b", "a--b", "a/*b*/", "$1", "1a", "\"a", "\"\"",
            "\"a\"b", "a\"b\"", "é", "a\0", "\"a\0\"",
        ];
        for prefix in bad {
            assert!(table(prefix).is_err(), "{prefix:?}");
        }
        // `_execution_runner` has 17 bytes.
        assert!(table(&"a".repeat(46)).is_ok());
        assert!(table(&"a".repeat(47)).is_err());
        assert!(table(&format!("\"{}\"", "é".repeat(24))).is_err());
        assert!(table(&format!("{}.a", "s".repeat(63))).is_ok());
        assert!(table(&format!("{}.a", "s".repeat(64))).is_err());
        let names = Names::read("ops.app").unwrap();
        assert_eq!(
            names.fill("{execution_wake} {execution}"),
            r#""app_execution_wake" "ops"."app_execution""#
        );
        let odd = Names::read("\"a{format}\"").unwrap();
        let filled = odd.fill("'{}' {plan}, {other} {format}");
        let expected = r#"'{}' "a{format}_plan", {other} "a{format}_format""#;
        assert_eq!(filled, expected);
        assert!(names.channel().len() <= LONGEST);
        let other = Names::read("app").unwrap();
        assert_ne!(names.channel(), other.channel());
    }
}
