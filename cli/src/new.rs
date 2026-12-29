//! A new project, from an example of this version.

use crate::inspector::Trouble;
use crate::{Answer, Said, tell};
use clap::Args;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

struct Template {
    name: &'static str,
    about: &'static str,
    files: &'static [(&'static str, &'static str)],
}

const TEMPLATES: &[Template] = include!("../templates/list.rs");

/// Makes a new project, without a network
#[derive(Args, Debug)]
pub(crate) struct New {
    /// Its directory, which must not be there yet. The last part is its name
    path: PathBuf,
    #[arg(long, default_value = TEMPLATES[0].name, value_parser = names(), help = about())]
    template: String,
}

fn names() -> Vec<&'static str> {
    TEMPLATES.iter().map(|template| template.name).collect()
}

fn about() -> String {
    let about = TEMPLATES.iter();
    let about = about.map(|template| format!("{}: {}", template.name, template.about));
    format!(
        "What it begins with. {}",
        about.collect::<Vec<_>>().join(". ")
    )
}

impl New {
    pub(crate) fn run(&self) -> Answer {
        let usage = |why: String| Trouble::Usage(why);
        let name = self.path.file_name().and_then(|name| name.to_str());
        let template = TEMPLATES
            .iter()
            .find(|template| template.name == self.template);
        let (Some(name), Some(template)) = (name, template) else {
            return Err(usage(format!(
                "{} has no name for a project",
                self.path.display()
            )));
        };
        let files: Vec<_> = template
            .files
            .iter()
            .map(|(path, text)| {
                (
                    *path,
                    text.replace(&format!("example-{}", template.name), name),
                )
            })
            .collect();
        if !is_name(name)
            || files
                .iter()
                .any(|(path, text)| *path == "Cargo.toml" && depends_on(text, name))
        {
            return Err(usage(format!(
                "a project cannot have the name {name:?}: it has lower-case letters, digits, `-` \
                 and `_`, begins with a letter, and is not that of a crate it needs"
            )));
        }
        write(&self.path, &files).map_err(|error| {
            let why = if error.kind() == ErrorKind::AlreadyExists {
                "it is there already".to_owned()
            } else {
                error.to_string()
            };
            usage(format!("{}: {why}", self.path.display()))
        })?;
        Ok(Said::yes(format!(
            "{name} is there. This runs it, and `src/main.rs` says what to try:\n\n  cd {}\n  cargo run\n",
            tell::quote(&self.path.display().to_string())
        )))
    }
}

fn is_name(name: &str) -> bool {
    let is_allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_".contains(c);
    // These are part of Rust itself.
    let is_taken = ["alloc", "core", "proc-macro", "std", "test"].contains(&name);
    name.starts_with(|c: char| c.is_ascii_lowercase()) && name.chars().all(is_allowed) && !is_taken
}

fn depends_on(manifest: &str, name: &str) -> bool {
    let mut lines = manifest
        .lines()
        .skip_while(|line| *line != "[dependencies]");
    lines.any(|line| line.split_once(" = ").is_some_and(|(key, _)| key == name))
}

fn write(project: &Path, files: &[(&str, String)]) -> io::Result<()> {
    if let Some(parent) = project.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::create_dir(project)?;
    for (path, text) in files {
        let path = project.join(path);
        if let Some(directory) = path.parent() {
            fs::create_dir_all(directory)?;
        }
        fs::write(path, text)?;
    }
    fs::write(project.join(".gitignore"), "/target\n")
}
