//! Collects the types of all operations into `components.schemas`.
//!
//! Each schema arrives as a JSON Schema document of its own, with the types it
//! uses in `$defs`. Inside an OpenAPI document those references would point
//! nowhere, and a type used by two routes would appear twice.

use ranvier_http::TypeSchema;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// Which way the JSON goes. `serde` can make one type look different in each: a
/// field with a default can be left out of a request, but an answer has it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Direction {
    Request,
    Response,
}

/// A type name together with everything the type refers to. Equal identities
/// describe the same JSON.
pub(crate) type Identity = (String, String);

/// A schema whose references wait for the final component names.
pub(crate) struct Pending {
    schema: Value,
    /// `$defs` key in the source document → the type it stands for.
    targets: BTreeMap<String, Identity>,
}

/// One form of a named type.
struct Form {
    identity: Identity,
    content: Pending,
    in_response: bool,
}

#[derive(Default)]
pub(crate) struct Components {
    /// In the order of the routes.
    forms: Vec<Form>,
}

impl Components {
    pub(crate) fn add(&mut self, source: &TypeSchema, direction: Direction) -> Pending {
        let mut root = source.schema.clone();
        // `$defs` key → type name and schema.
        let mut definitions: BTreeMap<String, (String, Value)> = BTreeMap::new();
        if let Some(object) = root.as_object_mut() {
            object.remove("$schema");
            if let Some(Value::Object(defs)) = object.remove("$defs") {
                for (name, mut schema) in defs {
                    drop_redundant_title(&mut schema, &name);
                    definitions.insert(name.clone(), (name, schema));
                }
            }
        }
        if let Some(name) = source.name.clone() {
            drop_redundant_title(&mut root, &name);
            // A recursive type can also be among its own definitions. Another
            // type of the same name can be there too, and keeps its entry.
            let mut key = name.clone();
            let root_type = loop {
                let candidate = with_named_root(&root, &key);
                match definitions.get(&key) {
                    Some((_, schema)) if with_named_root(schema, &key) != candidate => {
                        key.push('\'');
                    }
                    _ => break candidate,
                }
            };
            for (_, schema) in definitions.values_mut() {
                *schema = with_named_root(schema, &key);
            }
            root = json!({ "$ref": reference(&key) });
            definitions.insert(key, (name, root_type));
        }

        let targets: BTreeMap<String, Identity> = definitions
            .iter()
            .map(|(key, (name, _))| (key.clone(), (name.clone(), closure(key, &definitions))))
            .collect();
        for (key, (_, schema)) in definitions {
            let identity = &targets[&key];
            let in_response = direction == Direction::Response;
            if let Some(form) = self.forms.iter_mut().find(|f| f.identity == *identity) {
                form.in_response |= in_response;
            } else {
                self.forms.push(Form {
                    identity: identity.clone(),
                    content: Pending {
                        schema,
                        targets: targets.clone(),
                    },
                    in_response,
                });
            }
        }
        Pending {
            schema: root,
            targets,
        }
    }

    /// Names every type. One that looks different in a request is `Name` in answers
    /// and `NameInput` in requests. Different types of one name in the same direction
    /// are conflicts.
    pub(crate) fn finish(self) -> Resolved {
        let types: BTreeSet<&String> = self.forms.iter().map(|f| &f.identity.0).collect();
        let bases: BTreeSet<String> = types.iter().map(|name| component_name(name)).collect();
        let mut names: BTreeMap<Identity, String> = BTreeMap::new();
        let mut conflicts = BTreeSet::new();
        let mut used = BTreeSet::new();

        for type_name in types {
            let base = component_name(type_name);
            let (written, read): (Vec<_>, Vec<_>) = self
                .forms
                .iter()
                .filter(|form| form.identity.0 == *type_name)
                .partition(|form| form.in_response);
            if used.contains(&base) || written.len() > 1 || read.len() > 1 {
                conflicts.insert(type_name.clone());
            }
            let read_stem = if written.is_empty() {
                base.clone()
            } else {
                format!("{base}Input")
            };
            for (forms, stem) in [(written, base.clone()), (read, read_stem)] {
                for form in forms {
                    let name = std::iter::once(stem.clone())
                        .chain((2..).map(|number| format!("{stem}{number}")))
                        .find(|name| {
                            !used.contains(name) && (*name == base || !bases.contains(name))
                        })
                        .unwrap_or_default();
                    used.insert(name.clone());
                    names.insert(form.identity.clone(), name);
                }
            }
        }

        let schemas = self
            .forms
            .iter()
            .map(|form| (names[&form.identity].clone(), form.content.resolve(&names)))
            .collect();
        Resolved {
            names,
            schemas,
            conflicts,
        }
    }
}

/// The result of [`Components::finish`].
pub(crate) struct Resolved {
    pub(crate) names: BTreeMap<Identity, String>,
    pub(crate) schemas: BTreeMap<String, Value>,
    /// Type names that stand for more than one type.
    pub(crate) conflicts: BTreeSet<String>,
}

impl Pending {
    /// A schema without references.
    pub(crate) fn of(schema: Value) -> Self {
        Self {
            schema,
            targets: BTreeMap::new(),
        }
    }

    /// Points every reference at the component of its type.
    pub(crate) fn resolve(&self, names: &BTreeMap<Identity, String>) -> Value {
        let mut schema = self.schema.clone();
        each_reference(&mut schema, &mut |reference| {
            if let Some(identity) = definition_key(reference).and_then(|k| self.targets.get(&k)) {
                *reference = format!("{COMPONENTS}{}", names[identity]);
            }
        });
        schema
    }
}

const DEFS: &str = "#/$defs/";
const COMPONENTS: &str = "#/components/schemas/";

/// The type at `key` and all those it reaches, as a text.
fn closure(key: &str, definitions: &BTreeMap<String, (String, Value)>) -> String {
    let mut reached = BTreeMap::new();
    let mut open = vec![key.to_string()];
    while let Some(key) = open.pop() {
        let Some((_, schema)) = definitions.get(&key) else {
            continue;
        };
        if reached.contains_key(&key) {
            continue;
        }
        let mut schema = schema.clone();
        each_reference(&mut schema, &mut |reference| {
            open.extend(definition_key(reference));
        });
        reached.insert(key, schema);
    }
    json!(reached).to_string()
}

fn each_reference(value: &mut Value, visit: &mut impl FnMut(&mut String)) {
    match value {
        Value::Object(object) => {
            for (key, value) in object {
                match value {
                    Value::String(reference) if key == "$ref" => visit(reference),
                    value => each_reference(value, visit),
                }
            }
        }
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| each_reference(item, visit)),
        _ => {}
    }
}

/// Inside a document `#` is the root type; name it like the others.
fn with_named_root(schema: &Value, key: &str) -> Value {
    let mut schema = schema.clone();
    each_reference(&mut schema, &mut |target| {
        if target == "#" {
            *target = reference(key);
        }
    });
    schema
}

/// A root schema has its type name as title; the same type has none where
/// another type refers to it.
fn drop_redundant_title(schema: &mut Value, name: &str) {
    if let Some(object) = schema.as_object_mut()
        && object.get("title").and_then(Value::as_str) == Some(name)
    {
        object.remove("title");
    }
}

/// The `$defs` key a reference names: a JSON pointer in a URI fragment.
pub(crate) fn definition_key(reference: &str) -> Option<String> {
    let encoded = reference.strip_prefix(DEFS)?.as_bytes();
    let mut bytes = Vec::with_capacity(encoded.len());
    let mut at = 0;
    while at < encoded.len() {
        let escaped = (encoded[at] == b'%')
            .then(|| encoded.get(at + 1..at + 3))
            .flatten()
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        bytes.push(escaped.unwrap_or(encoded[at]));
        at += if escaped.is_some() { 3 } else { 1 };
    }
    let pointer = String::from_utf8(bytes).ok()?;
    Some(pointer.replace("~1", "/").replace("~0", "~"))
}

/// The reverse of [`definition_key`].
fn reference(key: &str) -> String {
    let pointer = key.replace('~', "~0").replace('/', "~1");
    format!("{DEFS}{}", pointer.replace('%', "%25"))
}

/// OpenAPI allows letters, digits, `.`, `-` and `_` in a component name.
fn component_name(type_name: &str) -> String {
    type_name
        .chars()
        .map(|c| match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '.' | '-' | '_' => c,
            _ => '_',
        })
        .collect()
}
