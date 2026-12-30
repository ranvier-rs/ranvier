//! Counts code: lines with at least one token, without comments, blank lines
//! and test code. The numbers decide nothing but when to stop and look.

use crate::Result;
use proc_macro2::{Delimiter, TokenStream, TokenTree};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// The most code a crate may have before its scope is looked at again. 0.59,
/// counted the same way, had 20,638 lines in `ranvier-core` and
/// `ranvier-runtime`, 5,702 in `ranvier-http` and 3,458 in `ranvier-inspector`.
const LIMITS: [(&str, usize); 3] = [
    // One state machine holds the rules that were in every kind of step: 63 %.
    // Schedules, encryption and what operators do are in it too. 0.59 had them
    // elsewhere or not at all. With 0.61 it keeps journals in any database that
    // has transactions: 66 %.
    ("crates/ranvier/src", 13_600),
    // With forms, uploads and WebSocket, and without the executor.
    ("crates/ranvier-http/src", 5_702),
    // No HTTP server of its own: 60 %.
    ("crates/ranvier-inspector/src", 2_075),
];

/// The size of every crate; an error if one is above its limit.
pub(crate) fn check() -> Result<String> {
    let mut report = String::new();
    let mut above = Vec::new();
    for package in crate::PUBLISHED {
        let directory = match package {
            "ranvier-cli" => "cli/src".to_owned(),
            _ => format!("crates/{package}/src"),
        };
        let lines = count(Path::new(&directory))?;
        write!(report, "{lines:>7}  {directory}")?;
        if let Some((_, limit)) = LIMITS.iter().find(|(limited, _)| *limited == directory) {
            write!(report, "  of {limit}")?;
            if lines > *limit {
                above.push(format!("{directory} has {lines} lines, more than {limit}"));
            }
        }
        report.push('\n');
    }
    if above.is_empty() {
        Ok(report)
    } else {
        Err(format!("{report}{}", above.join("\n")).into())
    }
}

/// The size of any directory, for a comparison.
pub(crate) fn print(directories: &[&str]) -> Result {
    let mut sum = 0;
    for directory in directories {
        let lines = count(Path::new(directory))?;
        println!("{lines:>7}  {directory}");
        sum += lines;
    }
    println!("{sum:>7}  together");
    Ok(())
}

fn count(directory: &Path) -> Result<usize> {
    let mut lines = 0;
    let mut test_files = BTreeSet::new();
    let mut counted = Vec::new();
    for file in rust_files(directory)? {
        let tokens = tokens(&file)?;
        let mut code = Code::default();
        code.read(tokens);
        // `#[cfg(test)] mod name;` lies beside the file, or below its name.
        let parent = file.parent().unwrap_or(directory);
        let stem = file.file_stem().unwrap_or_default();
        for module in code.test_modules {
            for place in [parent.join(&module), parent.join(stem).join(&module)] {
                test_files.insert(place.with_extension("rs"));
                test_files.insert(place);
            }
        }
        counted.push((file, code.lines.len()));
    }
    for (file, code) in counted {
        let of_tests = file
            .ancestors()
            .any(|place| test_files.contains(place) || place.ends_with("testing"));
        if !of_tests && !file.ends_with("testing.rs") {
            lines += code;
        }
    }
    Ok(lines)
}

/// All `.rs` files below a directory, sorted; none if there is no directory.
/// A module that is one file (`name.rs`) is found under its name as well.
pub(crate) fn rust_files(directory: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let file = directory.with_extension("rs");
    if file.is_file() {
        files.push(file);
    }
    if directory.is_dir() {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(directory)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<std::io::Result<_>>()?;
        entries.sort();
        for entry in entries {
            if entry.is_dir() {
                files.extend(rust_files(&entry)?);
            } else if entry.extension().is_some_and(|extension| extension == "rs") {
                files.push(entry);
            }
        }
    }
    files.sort();
    files.dedup();
    Ok(files)
}

/// The tokens of a file. Comments are gone; documentation is an attribute.
pub(crate) fn tokens(file: &Path) -> Result<TokenStream> {
    std::fs::read_to_string(file)?
        .parse()
        .map_err(|error| format!("{}: {error}", file.display()).into())
}

#[derive(Default)]
struct Code {
    lines: BTreeSet<usize>,
    test_modules: Vec<String>,
}

impl Code {
    fn read(&mut self, tokens: TokenStream) {
        let mut tokens = tokens.into_iter().peekable();
        while let Some(token) = tokens.next() {
            if let TokenTree::Punct(punct) = &token
                && punct.as_char() == '#'
            {
                if matches!(tokens.peek(), Some(TokenTree::Punct(next)) if next.as_char() == '!') {
                    tokens.next();
                }
                let attribute = match tokens.peek() {
                    Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Bracket => {
                        group.stream().to_string().replace(' ', "")
                    }
                    _ => String::new(),
                };
                if attribute.starts_with("doc=") {
                    tokens.next();
                    continue;
                }
                if attribute == "cfg(test)" {
                    tokens.next();
                    self.skip_item(&mut tokens);
                    continue;
                }
            }
            match token {
                TokenTree::Group(group) => {
                    self.lines.insert(group.span_open().start().line);
                    self.lines.insert(group.span_close().end().line);
                    self.read(group.stream());
                }
                token => {
                    let span = token.span();
                    self.lines.extend(span.start().line..=span.end().line);
                }
            }
        }
    }

    /// Passes over the item behind `#[cfg(test)]`: up to its body or its `;`.
    fn skip_item(&mut self, tokens: &mut impl Iterator<Item = TokenTree>) {
        let mut before = String::new();
        let mut last = String::new();
        for token in tokens {
            match &token {
                TokenTree::Group(group) if group.delimiter() == Delimiter::Brace => return,
                TokenTree::Punct(punct) if punct.as_char() == ';' => {
                    if before == "mod" {
                        self.test_modules.push(last);
                    }
                    return;
                }
                _ => before = std::mem::replace(&mut last, token.to_string()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(source: &str) -> Code {
        let mut code = Code::default();
        code.read(source.parse().unwrap());
        code
    }

    #[test]
    fn only_lines_with_code_count() {
        let source = "\
//! Module.

/// Documentation
/// of two lines.
#[derive(Clone)]
struct A; // a comment

/* a longer
   comment */
fn f() {
    // nothing

    let text = \"one
two\";
}
";
        assert_eq!(read(source).lines, [5, 6, 10, 13, 14, 15].into());
    }

    #[test]
    fn test_code_does_not_count() {
        let source = "\
fn f() {}
#[cfg(test)]
use std::fmt;
#[cfg(test)]
#[allow(unused)]
mod tests {
    fn g() {}
}
#[cfg(test)]
mod elsewhere;
fn h() {}
";
        let code = read(source);
        assert_eq!(code.lines, [1, 11].into());
        assert_eq!(code.test_modules, ["elsewhere"]);
    }
}
