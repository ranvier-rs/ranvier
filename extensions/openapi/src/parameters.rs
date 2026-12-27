//! Turns the type of a query string or path into OpenAPI parameters.

use crate::components::{Components, Direction, Pending, definition_key};
use ranvier_http::TypeSchema;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// A parameter whose schema waits for the final component names.
pub(crate) struct Parameter {
    pub name: String,
    pub required: bool,
    pub schema: Pending,
}

/// Why a type cannot be sent as parameters: the name of the offending field, or
/// `None` if the type is not a struct.
pub(crate) type Unsupported = Option<String>;

/// One parameter per field of the type.
pub(crate) fn parameters(
    source: &TypeSchema,
    types: &mut Components,
) -> Result<Vec<Parameter>, Unsupported> {
    let empty = serde_json::Map::new();
    let definitions = source.schema["$defs"].as_object().unwrap_or(&empty);
    let fields = source.schema["properties"].as_object().ok_or(None)?;
    let required: Vec<&str> = source.schema["required"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();

    fields
        .iter()
        .map(|(name, schema)| {
            let mut schema = without_null(schema.clone());
            if !is_plain(&schema, definitions, true) {
                return Err(Some(name.clone()));
            }
            // Hand on the definitions this field uses, not those of others.
            let used = reachable(&schema, definitions);
            if !used.is_empty()
                && let Some(object) = schema.as_object_mut()
            {
                object.insert("$defs".to_string(), json!(used));
            }
            let mut field = source.clone();
            field.name = None;
            field.schema = schema;
            Ok(Parameter {
                name: name.clone(),
                required: required.contains(&name.as_str()),
                schema: types.add(&field, Direction::Request),
            })
        })
        .collect()
}

/// A parameter is left out rather than sent as `null`.
fn without_null(mut schema: Value) -> Value {
    let Some(object) = schema.as_object_mut() else {
        return schema;
    };
    if let Some(Value::Array(types)) = object.get_mut("type") {
        types.retain(|kind| kind != "null");
        if let [only] = types.as_slice() {
            let only = only.clone();
            object.insert("type".to_string(), only);
        }
    }
    if object.get("default") == Some(&Value::Null) {
        object.remove("default");
    }
    if let Some(Value::Array(values)) = object.get_mut("enum") {
        values.retain(|value| !value.is_null());
    }
    if let Some(Value::Array(variants)) = object.get_mut("anyOf") {
        variants.retain(|variant| variant["type"] != "null");
        if let [Value::Object(only)] = variants.as_mut_slice() {
            let only = std::mem::take(only);
            object.remove("anyOf");
            for (key, value) in only {
                object.entry(key).or_insert(value);
            }
        }
    }
    schema
}

/// Whether a value fits a query string or path segment: a primitive, or with
/// `list` a list of them.
fn is_plain(schema: &Value, definitions: &serde_json::Map<String, Value>, list: bool) -> bool {
    if let Some(reference) = schema["$ref"].as_str() {
        return definition_key(reference)
            .and_then(|key| definitions.get(&key))
            .is_some_and(|target| is_plain(target, definitions, list));
    }
    for variants in ["oneOf", "anyOf", "allOf"] {
        if let Some(variants) = schema[variants].as_array() {
            return variants.iter().all(|v| is_plain(v, definitions, false));
        }
    }
    if schema["type"] == "array" {
        return list && is_plain(&schema["items"], definitions, false);
    }
    schema["type"] != "object" && schema.get("properties").is_none()
}

fn reachable<'a>(
    schema: &Value,
    definitions: &'a serde_json::Map<String, Value>,
) -> BTreeMap<String, &'a Value> {
    let mut found = BTreeMap::new();
    let mut open = vec![schema];
    while let Some(value) = open.pop() {
        match value {
            Value::Object(object) => {
                if let Some(key) = object
                    .get("$ref")
                    .and_then(Value::as_str)
                    .and_then(definition_key)
                    && let Some(target) = definitions.get(&key)
                    && found.insert(key, target).is_none()
                {
                    open.push(target);
                }
                open.extend(object.values());
            }
            Value::Array(items) => open.extend(items),
            _ => {}
        }
    }
    found
}
