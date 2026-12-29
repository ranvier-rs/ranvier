//! Makes parameters of a type that is read of a path or a query.

use crate::components::{Components, Direction, Pending, definition_key};
use ranvier_http::TypeSchema;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// A parameter whose schema waits for the names of the types.
pub(crate) struct Parameter {
    pub(crate) name: String,
    pub(crate) required: bool,
    pub(crate) schema: Pending,
}

/// Those of the path, by name. A type can be an object with the names, a list in
/// their order, or the value itself. What no type speaks of is a text.
pub(crate) fn of_path(
    names: &[String],
    sources: &[TypeSchema],
    types: &mut Components,
) -> Result<Vec<Parameter>, String> {
    let mut known = Known::default();
    for source in sources {
        let schema = &source.schema;
        if let Some(items) = schema["prefixItems"].as_array() {
            for (name, item) in names.iter().zip(items) {
                known.add(name, part(source, item), true, types)?;
            }
        } else if schema["properties"].is_object() {
            known.fields(source, types)?;
        } else if let ([name], false) = (names, schema["type"] == "object") {
            known.add(name, source.clone(), true, types)?;
        }
    }
    let parameters = names.iter().map(|name| Parameter {
        name: name.clone(),
        required: true,
        schema: known.0.remove(name).map_or_else(
            || Pending::of(json!({ "type": "string" })),
            |known| known.schema,
        ),
    });
    Ok(parameters.collect())
}

/// Those of the query. An error is the name of a field that cannot be one, or a
/// text without a name if the type says no names.
pub(crate) fn of_query(
    sources: &[TypeSchema],
    types: &mut Components,
) -> Result<Vec<Parameter>, String> {
    let mut known = Known::default();
    for source in sources.iter().filter(|it| it.schema["type"] != "null") {
        if !source.schema["properties"].is_object() {
            return Err("a type in it does not say the names".to_owned());
        }
        known.fields(source, types)?;
    }
    Ok(known.0.into_values().collect())
}

/// What the handler says of a name comes before what a policy says of it.
#[derive(Default)]
struct Known(BTreeMap<String, Parameter>);

impl Known {
    fn fields(&mut self, source: &TypeSchema, types: &mut Components) -> Result<(), String> {
        let required = source.schema["required"].as_array();
        let required = required.map(Vec::as_slice).unwrap_or_default();
        let fields = source.schema["properties"].as_object();
        for (name, schema) in fields.into_iter().flatten() {
            let is_required = required.iter().any(|it| it == name);
            self.add(name, part(source, schema), is_required, types)?;
        }
        Ok(())
    }

    fn add(
        &mut self,
        name: &str,
        mut source: TypeSchema,
        required: bool,
        types: &mut Components,
    ) -> Result<(), String> {
        let definitions = source.schema.as_object_mut();
        let definitions = definitions.and_then(|schema| schema.remove("$defs"));
        let definitions = match definitions {
            Some(Value::Object(definitions)) => definitions,
            _ => Map::new(),
        };
        let mut schema = without_null(source.schema);
        if !is_plain(&schema, &definitions, true) {
            return Err(format!("{name:?} is neither a value nor a list of values"));
        }
        // It takes along the types it uses, not those of other fields.
        let used = reachable(&schema, &definitions);
        if let Some(schema) = schema.as_object_mut().filter(|_| !used.is_empty()) {
            schema.insert("$defs".to_owned(), Value::Object(used));
        }
        source.schema = schema;
        if !self.0.contains_key(name) {
            let parameter = Parameter {
                name: name.to_owned(),
                required,
                schema: types.add(&source, Direction::Request),
            };
            self.0.insert(name.to_owned(), parameter);
        }
        Ok(())
    }
}

/// The type of one field, with all types that the whole knows.
fn part(source: &TypeSchema, schema: &Value) -> TypeSchema {
    let mut part = source.clone();
    part.name = None;
    part.schema = schema.clone();
    if let (Some(part), Some(all)) = (part.schema.as_object_mut(), source.schema.get("$defs")) {
        part.insert("$defs".to_owned(), all.clone());
    }
    part
}

/// A parameter is left out, and not sent as `null`.
fn without_null(mut schema: Value) -> Value {
    let Some(object) = schema.as_object_mut() else {
        return schema;
    };
    if let Some(Value::Array(types)) = object.get_mut("type") {
        types.retain(|kind| kind != "null");
        if let [only] = types.as_slice() {
            let only = only.clone();
            object.insert("type".to_owned(), only);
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

/// Whether it can be written as a text: one value, or with `list` a list of them.
fn is_plain(schema: &Value, definitions: &Map<String, Value>, list: bool) -> bool {
    if let Some(reference) = schema["$ref"].as_str() {
        let target = definition_key(reference).and_then(|key| definitions.get(&key));
        return target.is_some_and(|target| is_plain(target, definitions, list));
    }
    for variants in ["oneOf", "anyOf", "allOf"] {
        if let Some(variants) = schema[variants].as_array() {
            return variants.iter().all(|it| is_plain(it, definitions, false));
        }
    }
    if schema["type"] == "array" {
        return list && is_plain(&schema["items"], definitions, false);
    }
    schema["type"] != "object" && schema.get("properties").is_none()
}

fn reachable(schema: &Value, definitions: &Map<String, Value>) -> Map<String, Value> {
    let mut found = Map::new();
    let mut open = vec![schema];
    while let Some(value) = open.pop() {
        match value {
            Value::Object(object) => {
                let target = object.get("$ref").and_then(Value::as_str);
                if let Some(key) = target.and_then(definition_key)
                    && let Some(target) = definitions.get(&key)
                    && !found.contains_key(&key)
                {
                    found.insert(key, target.clone());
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
