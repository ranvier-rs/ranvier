//! The guides in `site/`. Their code is that of the examples, and a Korean page
//! names the English text it was made from.

use crate::Result;
use proc_macro2::{Delimiter, TokenStream, TokenTree};
use std::path::{Path, PathBuf};
use std::process::Command;

const PAGES: &str = "site/src/content/docs";
const FENCE: &str = "```";

/// Fails if a guide shows other code than its example has.
pub(crate) fn compare() -> Result {
    let mut broken = Vec::new();
    for page in with_front(pages(Path::new(PAGES))?) {
        let text = std::fs::read_to_string(&page)?;
        match with_code(&text) {
            Ok(now) if now == text => {}
            Ok(_) => broken.push(format!("{}: its code is not the example's", page.display())),
            Err(error) => broken.push(format!("{}: {error}", page.display())),
        }
    }
    let translations = translations()?;
    broken.extend(translations.wrong);
    for page in translations.behind {
        println!("note  {page}");
    }
    let menu = std::fs::read_to_string("site/astro.config.mjs")?;
    for page in pages(&Path::new(PAGES).join("guides"))? {
        let name = page.file_stem().unwrap_or_default().to_string_lossy();
        if !menu.contains(&format!("\"guides/{name}\"")) {
            broken.push(format!("{} is not in the menu", page.display()));
        }
    }
    if broken.is_empty() {
        Ok(())
    } else {
        broken.push("The code is written by `cargo xtask docs --write`".to_owned());
        Err(broken.join("\n").into())
    }
}

/// Fails if a page has no Korean one, or an old one.
pub(crate) fn translated() -> Result {
    let behind = translations()?.behind;
    if behind.is_empty() {
        Ok(())
    } else {
        Err(behind.join("\n").into())
    }
}

/// Writes the code of the examples into the guides.
pub(crate) fn write() -> Result {
    for page in with_front(pages(Path::new(PAGES))?) {
        let text = std::fs::read_to_string(&page)?;
        let now = with_code(&text).map_err(|error| format!("{}: {error}", page.display()))?;
        if now != text {
            std::fs::write(&page, now)?;
            println!("{}", page.display());
        }
    }
    Ok(())
}

/// The page in front of the repository has code of the examples too.
fn with_front(mut pages: Vec<PathBuf>) -> Vec<PathBuf> {
    pages.push(PathBuf::from("README.md"));
    pages
}

fn pages(directory: &Path) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(directory)? {
        let path = entry?.path();
        if path.is_dir() {
            found.extend(pages(&path)?);
        } else if path
            .extension()
            .is_some_and(|kind| kind == "md" || kind == "mdx")
        {
            found.push(path);
        }
    }
    found.sort();
    Ok(found)
}

/// The page with the code of the examples in its blocks. A block of Rust says
/// where it is from: `rust title="examples/order/src/main.rs" items="charge refund"`.
fn with_code(page: &str) -> Result<String> {
    let mut now = String::new();
    let mut lines = page.split_inclusive('\n');
    while let Some(line) = lines.next() {
        now.push_str(line);
        let Some(info) = line.strip_prefix(FENCE).map(str::trim) else {
            continue;
        };
        let is_rust = info == "rust" || info.starts_with("rust ");
        let end = loop {
            let line = lines.next().ok_or("a block of code does not end")?;
            if line.trim_end() == FENCE {
                break line;
            }
            if !is_rust {
                now.push_str(line);
            }
        };
        if is_rust {
            let (Some(file), Some(names)) = (attribute(info, "title"), attribute(info, "items"))
            else {
                return Err("a block of Rust needs the title and the items of an example".into());
            };
            let source = std::fs::read_to_string(Path::new(file))
                .map_err(|error| format!("{file}: {error}"))?;
            let code = names
                .split_whitespace()
                .map(|name| item(&source, name).map_err(|error| format!("{file}: {error}").into()))
                .collect::<Result<Vec<_>>>()?;
            now.push_str(&code.join("\n"));
        }
        now.push_str(end);
    }
    Ok(now)
}

fn attribute<'a>(info: &'a str, name: &str) -> Option<&'a str> {
    let (_, rest) = info.split_once(&format!(" {name}=\""))?;
    rest.split_once('"').map(|(value, _)| value)
}

/// The lines of a top-level item, with its comments and attributes. The name of
/// `impl From<User> for Caller` is `From:Caller`.
fn item(source: &str, wanted: &str) -> Result<String> {
    let tokens = source.parse::<TokenStream>();
    let mut tokens = tokens
        .map_err(|error| error.to_string())?
        .into_iter()
        .peekable();
    // Where the item began, its keyword and its name.
    let (mut first, mut keyword, mut name) = (None, String::new(), None::<String>);
    while let Some(token) = tokens.next() {
        let begun = *first.get_or_insert(token.span().start().line);
        let ends = match &token {
            TokenTree::Ident(ident) => {
                let ident = ident.to_string();
                if keyword.is_empty() {
                    if matches!(
                        ident.as_str(),
                        "fn" | "impl"
                            | "struct"
                            | "enum"
                            | "trait"
                            | "type"
                            | "static"
                            | "mod"
                            | "use"
                    ) || (ident == "const"
                        && !matches!(tokens.peek(), Some(TokenTree::Ident(next)) if next == "fn"))
                    {
                        keyword = ident;
                    }
                } else if let Some(name) = name.as_mut().filter(|_| keyword == "impl") {
                    let first = name.split(':').next().unwrap_or_default();
                    *name = format!("{first}:{ident}");
                } else if name.is_none() {
                    name = Some(ident);
                }
                false
            }
            TokenTree::Punct(punct) if punct.as_char() == '#' => {
                // `#![…]` and `//!` belong to the file.
                if matches!(tokens.peek(), Some(TokenTree::Punct(next)) if next.as_char() == '!') {
                    tokens.nth(1);
                    first = None;
                }
                false
            }
            TokenTree::Punct(punct) => punct.as_char() == ';',
            TokenTree::Group(group) => {
                group.delimiter() == Delimiter::Brace
                    && !matches!(keyword.as_str(), "const" | "static" | "type" | "use")
            }
            TokenTree::Literal(_) => false,
        };
        if ends {
            if name.as_deref() == Some(wanted) {
                let last = token.span().end().line;
                let lines = source.split_inclusive('\n');
                return Ok(lines.skip(begun - 1).take(last + 1 - begun).collect());
            }
            (first, keyword, name) = (None, String::new(), None);
        }
    }
    Err(format!("there is no `{wanted}`").into())
}

struct Translations {
    /// What stops a commit.
    wrong: Vec<String>,
    /// What is still to be translated. It stops a release only: before that a
    /// text would be translated again with every change of the API.
    behind: Vec<String>,
}

/// Compares the Korean pages with the English ones. A page says
/// `translates: <blob>` in its head: the hash Git gives the English text, so
/// that Git can show what has changed since.
fn translations() -> Result<Translations> {
    let (mut wrong, mut behind) = (Vec::new(), Vec::new());
    let korean = Path::new(PAGES).join("ko");
    for page in pages(&korean)? {
        let english = Path::new(PAGES).join(page.strip_prefix(&korean)?);
        let text = std::fs::read_to_string(&page)?;
        let hash = text
            .lines()
            .find_map(|line| line.strip_prefix("translates: "));
        if !english.is_file() {
            wrong.push(format!("{} has no English page", page.display()));
        } else if let Some(hash) = hash {
            let now = blob(&english)?;
            if hash != now {
                behind.push(format!(
                    "{} is out of date: `git diff {hash} {}`, then `translates: {now}`",
                    page.display(),
                    english.display()
                ));
            }
        } else {
            wrong.push(format!(
                "{} does not say what it translates",
                page.display()
            ));
        }
    }
    for page in pages(Path::new(PAGES))? {
        let korean = korean.join(page.strip_prefix(PAGES)?);
        if !page.starts_with(Path::new(PAGES).join("ko")) && !korean.is_file() {
            behind.push(format!("{} is not there yet", korean.display()));
        }
    }
    Ok(Translations { wrong, behind })
}

fn blob(file: &Path) -> Result<String> {
    let output = Command::new("git").arg("hash-object").arg(file).output()?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
    }
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = "\
//! The file.
#![allow(dead_code)]

/// Two of them.
const PAIR: [u8; 2] = { [1, 2] };

#[derive(Clone)]
struct Unit(u8);

pub const fn one() -> Unit {
    // Not lost.
    Unit(1)
}

impl Unit {
    fn hidden() {}
}

impl From<u8> for Unit {
    fn from(_: u8) -> Self {}
}

/// The last.
async fn two(_: Unit) {}
";

    #[test]
    fn an_item_comes_with_its_comments_and_nothing_else() {
        for (name, code) in [
            (
                "PAIR",
                "/// Two of them.\nconst PAIR: [u8; 2] = { [1, 2] };\n",
            ),
            ("Unit", "#[derive(Clone)]\nstruct Unit(u8);\n"),
            (
                "one",
                "pub const fn one() -> Unit {\n    // Not lost.\n    Unit(1)\n}\n",
            ),
            ("two", "/// The last.\nasync fn two(_: Unit) {}\n"),
            (
                "From:Unit",
                "impl From<u8> for Unit {\n    fn from(_: u8) -> Self {}\n}\n",
            ),
        ] {
            assert_eq!(item(SOURCE, name).unwrap(), code);
        }
        assert!(item(SOURCE, "hidden").is_err());
    }

    #[test]
    fn the_first_item_does_not_get_what_belongs_to_the_file() {
        let source = "//! The file.\n#![allow(x)]\nfn first() {}\n";
        assert_eq!(item(source, "first").unwrap(), "fn first() {}\n");
    }

    #[test]
    fn a_block_gets_the_code_it_names() {
        // Tests run in the directory of the crate.
        let page = "Text\n```rust title=\"src/docs.rs\" items=\"PAGES FENCE\"\nold\n```\n\
                    ```sh\nrust\n```\n";
        let now = with_code(page).unwrap();
        assert_eq!(
            now,
            format!(
                "Text\n```rust title=\"src/docs.rs\" items=\"PAGES FENCE\"\n\
                 const PAGES: &str = \"{PAGES}\";\n\nconst FENCE: &str = \"{FENCE}\";\n```\n\
                 ```sh\nrust\n```\n"
            )
        );
        assert_eq!(with_code(&now).unwrap(), now);
    }

    #[test]
    fn code_that_is_from_nowhere_is_refused() {
        for page in [
            "```rust\nfn f() {}\n```\n",
            "```rust title=\"src/docs.rs\"\n```\n",
            "```rust title=\"src/docs.rs\" items=\"nothing\"\n```\n",
            "```rust title=\"src/no.rs\" items=\"f\"\n```\n",
            "```sh\n",
        ] {
            assert!(with_code(page).is_err(), "{page}");
        }
    }
}
