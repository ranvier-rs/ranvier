//! What `ranvier new` writes: the examples, for a project that has no workspace around it.
//! The crate on crates.io does not have the examples, so there is a copy of them in it.

use crate::Result;
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

const TEMPLATES: &str = "cli/templates";

/// The examples, and what `ranvier new` says of them. The first is what one gets if one
/// does not choose.
const MADE_OF: [(&str, &str); 2] = [
    (
        "order",
        "An order in several steps, with an API over HTTP. It needs no database",
    ),
    ("hello", "An API over HTTP without a workflow"),
];

/// Everything below [`TEMPLATES`], by its path.
type Files = BTreeMap<String, String>;

pub(crate) fn compare() -> Result {
    let there = if Path::new(TEMPLATES).is_dir() {
        read(Path::new(TEMPLATES))?
    } else {
        Files::new()
    };
    if there == made()? {
        Ok(())
    } else {
        Err("the templates are not as the examples: `cargo xtask templates --write`".into())
    }
}

pub(crate) fn write() -> Result {
    let made = made()?;
    if Path::new(TEMPLATES).exists() {
        std::fs::remove_dir_all(TEMPLATES)?;
    }
    for (path, text) in made {
        let path = Path::new(TEMPLATES).join(path);
        std::fs::create_dir_all(path.parent().ok_or("a file is in a directory")?)?;
        std::fs::write(path, text)?;
    }
    Ok(())
}

/// Makes a project of every template and tests it. It gets the crates of this repository,
/// and of all others the versions that were tested here: nothing is downloaded.
pub(crate) fn test() -> Result {
    let own = format!("ranvier-new-{}", std::process::id());
    let directory = std::env::temp_dir().join(own);
    std::fs::create_dir_all(&directory)?;
    let result = MADE_OF.iter().try_for_each(|(name, _)| {
        let here = std::env::current_dir()?;
        let project = directory.join(format!("my-{name}"));
        let mut new = Command::new("cargo");
        new.args(["run", "--locked", "-p", "ranvier-cli", "--", "new"])
            .args(["--template", name])
            .arg(&project);
        run(new)?;
        std::fs::copy("Cargo.lock", project.join("Cargo.lock"))?;
        let mut test = Command::new("cargo");
        test.args(["test", "--offline"]).current_dir(&project);
        for package in crate::PUBLISHED {
            let path = here.join("crates").join(package);
            if path.is_dir() {
                let patch = format!("patch.crates-io.{package}.path={path:?}");
                test.args(["--config", &patch]);
            }
        }
        run(test)
    });
    std::fs::remove_dir_all(&directory)?;
    result
}

fn run(mut command: Command) -> Result {
    let target = std::env::current_dir()?.join("target/gate");
    let output = command.env("CARGO_TARGET_DIR", target).output()?;
    if output.status.success() {
        return Ok(());
    }
    Err(String::from_utf8_lossy(&output.stderr).into_owned().into())
}

/// With `/` in the paths on every system.
fn read(directory: &Path) -> Result<Files> {
    let mut files = Files::new();
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name().into_string();
        let name = name.map_err(|name| format!("{name:?} is no text"))?;
        if entry.path().is_dir() {
            let inner = read(&entry.path())?.into_iter();
            files.extend(inner.map(|(path, text)| (format!("{name}/{path}"), text)));
        } else {
            files.insert(name, std::fs::read_to_string(entry.path())?);
        }
    }
    Ok(files)
}

fn made() -> Result<Files> {
    let workspace = std::fs::read_to_string("Cargo.toml")?;
    let mut all = Files::new();
    let mut list = "// Made of examples/ by `cargo xtask templates --write`.\n&[\n".to_owned();
    for (name, about) in MADE_OF {
        list += &format!("    Template {{\n        name: {name:?},\n        about: {about:?},\n");
        list += "        files: &[\n";
        for (path, text) in read(&Path::new("examples").join(name))? {
            let (kept, text) = match path.as_str() {
                // Cargo leaves out a directory that has a `Cargo.toml` when it packs the crate.
                "Cargo.toml" => ("manifest.toml", manifest(&text, &workspace)?),
                _ => (path.as_str(), text),
            };
            let kept = format!("{name}/{kept}");
            list += &format!("            ({path:?}, include_str!({kept:?})),\n");
            all.insert(kept, text);
        }
        list += "        ],\n    },\n";
    }
    list += "]\n";
    all.insert("list.rs".to_owned(), list);
    Ok(all)
}

/// The manifest of an example, with everything it has from the workspace written out.
fn manifest(example: &str, workspace: &str) -> Result<String> {
    let mut made = String::new();
    let mut section = "";
    for line in example.lines() {
        if line.starts_with('[') {
            section = line;
        }
        let (key, value) = line.split_once(" = ").unwrap_or((line, ""));
        let line = match (section, key) {
            // It is about the example.
            ("[lints]", _) | ("[package]", "description" | "license.workspace") => continue,
            ("[package]", "version") => "version = \"0.1.0\"".to_owned(),
            ("[package]", _) if let Some(key) = key.strip_suffix(".workspace") => {
                let value = find(workspace, "[workspace.package]", key)?;
                format!("{key} = {value}")
            }
            _ if value.contains("workspace = true") => {
                let shared = find(workspace, "[workspace.dependencies]", key)?;
                format!("{key} = {}", dependency(shared, value))
            }
            _ => line.to_owned(),
        };
        made += &line;
        made.push('\n');
    }
    Ok(made.trim_end().to_owned() + "\n")
}

fn find<'a>(manifest: &'a str, section: &str, key: &str) -> Result<&'a str> {
    let lines = manifest.lines().skip_while(|line| *line != section).skip(1);
    lines
        .take_while(|line| !line.starts_with('['))
        .find_map(|line| line.strip_prefix(key)?.strip_prefix(" = "))
        .ok_or_else(|| format!("{section} has no {key}").into())
}

/// `{ version = "1", features = ["a", "b"] }`, of what the workspace says and what the
/// example adds to it.
fn dependency(shared: &str, own: &str) -> String {
    let mut version = shared;
    let mut rest = Vec::new();
    if shared.starts_with('{') {
        version = part(shared, "version").unwrap_or_default();
        if part(shared, "default-features").is_some() {
            rest.push("default-features = false".to_owned());
        }
    }
    // A project can take the next patch of this library.
    let version = version.replace('=', "");
    let mut features: Vec<_> = [shared, own]
        .into_iter()
        .filter_map(|table| part(table, "features"))
        .flat_map(|list| list.trim_matches(['[', ']']).split(", "))
        .collect();
    features.sort_unstable();
    features.dedup();
    if !features.is_empty() {
        rest.push(format!("features = [{}]", features.join(", ")));
    }
    if rest.is_empty() {
        version
    } else {
        format!("{{ version = {version}, {} }}", rest.join(", "))
    }
}

/// The value of a key in a table on one line.
fn part<'a>(table: &'a str, key: &str) -> Option<&'a str> {
    // `default-features` ends like `features`.
    let (_, value) = table.split_once(&format!(" {key} = "))?;
    let end = if value.starts_with('[') {
        value.find(']')? + 1
    } else {
        value.find([',', ' '])?
    };
    Some(&value[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_manifest_stands_alone() {
        let workspace = "[workspace.package]\nedition = \"2024\"\n\n[workspace.dependencies]\n\
            ours = { path = \"crates/ours\", version = \"=0.60.0\" }\nplain = \"1\"\n\
            tokio = { version = \"1.44\", default-features = false, features = [\"rt\", \"time\"] }\n";
        let example = "[package]\nname = \"example-x\"\ndescription = \"One\"\nversion = \"0.0.0\"\n\
            edition.workspace = true\nlicense.workspace = true\n\n[dependencies]\n\
            ours = { workspace = true, features = [\"http\"] }\nplain = { workspace = true }\n\
            tokio = { workspace = true, features = [\"net\", \"rt\"] }\n\n[lints]\nworkspace = true\n";
        let expected = "[package]\nname = \"example-x\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
            [dependencies]\nours = { version = \"0.60.0\", features = [\"http\"] }\nplain = \"1\"\n\
            tokio = { version = \"1.44\", default-features = false, features = [\"net\", \"rt\", \"time\"] }\n";
        assert_eq!(manifest(example, workspace).unwrap(), expected);
    }
}
