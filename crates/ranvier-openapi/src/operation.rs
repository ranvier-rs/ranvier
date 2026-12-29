//! One route as an operation.

use crate::components::{Components, Direction, Identity, Pending};
use crate::parameters::{Parameter, of_path, of_query};
use crate::set;
use ranvier_http::{Contract, Header};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// What an operation can be. OpenAPI knows no others.
const METHODS: [&str; 8] = [
    "GET", "PUT", "POST", "DELETE", "OPTIONS", "HEAD", "PATCH", "TRACE",
];

/// An operation whose types wait for their names.
pub(crate) struct Operation<'a> {
    pub(crate) contract: &'a Contract,
    pub(crate) method: String,
    pub(crate) path: String,
    id: String,
    /// Where it is, and the parameter.
    parameters: Vec<(&'static str, Parameter)>,
    body: Option<Media>,
    /// For every status, and for `default`.
    answers: BTreeMap<String, Answer<'a>>,
}

struct Answer<'a> {
    description: &'a str,
    contents: Vec<Media>,
    headers: &'a [Header],
}

/// A media type, and the type of the value in it.
type Media = (String, Option<Pending>);
type Names = BTreeMap<Identity, String>;

impl<'a> Operation<'a> {
    pub(crate) fn read(contract: &'a Contract, types: &mut Components) -> Result<Self, String> {
        let path = &contract.path;
        let method = contract.method.as_ref().map(|method| method.as_str());
        let Some(method) = method.filter(|method| METHODS.contains(method)) else {
            let method = method.unwrap_or("any method");
            return Err(format!(
                "{method} of {path} cannot be described: it has to be internal()"
            ));
        };
        let here = |why: String| format!("{method} {path}: {why}");
        if path.contains("{{") || path.contains("}}") {
            return Err(here("a brace in a path cannot be described".to_owned()));
        }
        let works = |answer: &ranvier_http::Answer| {
            let status = answer.status;
            status.is_some_and(|status| status.as_u16() < 400)
        };
        if !contract.answers.iter().any(works) {
            return Err(here(
                "the type does not say what is answered if it works: Route::answers does".into(),
            ));
        }

        let names = names(path);
        let in_path = of_path(&names, &contract.path_params, types)
            .map_err(|why| here(format!("the path cannot be described: {why}")))?;
        let in_query = of_query(&contract.query_params, types)
            .map_err(|why| here(format!("the query cannot be described: {why}")))?;
        let in_path = in_path.into_iter().map(|parameter| ("path", parameter));
        let in_query = in_query.into_iter().map(|parameter| ("query", parameter));

        let mut media = |content: &ranvier_http::Content, direction| {
            let schema = content.schema.as_ref();
            let schema = schema.map(|schema| types.add(schema, direction));
            (content.media_type.clone(), schema)
        };
        let body = contract.body.as_ref();
        let body = body.map(|body| media(body, Direction::Request));
        let answers = contract.answers.iter().map(|answer| {
            let status = answer.status.map(|status| status.as_str().to_owned());
            let contents = answer.contents.iter();
            let contents = contents.map(|content| media(content, Direction::Response));
            let answer = Answer {
                description: &answer.description,
                contents: contents.collect(),
                headers: &answer.headers,
            };
            (status.unwrap_or_else(|| "default".to_owned()), answer)
        });
        Ok(Self {
            answers: answers.collect(),
            contract,
            method: method.to_ascii_lowercase(),
            path: path.replace("{*", "{"),
            id: contract.id.clone().unwrap_or_else(|| id_of(method, path)),
            parameters: in_path.chain(in_query).collect(),
            body,
        })
    }

    /// Why a client could not tell the two apart.
    pub(crate) fn clashes(&self, other: &Self) -> Option<String> {
        let (one, two) = (self.name(), other.name());
        if one == two {
            return Some(format!("{one} is there twice"));
        }
        if self.path != other.path && shape(&self.path) == shape(&other.path) {
            let (one, two) = (&self.path, &other.path);
            return Some(format!("{one} and {two} are the same path"));
        }
        let id = &self.id;
        (*id == other.id).then(|| format!("{one} and {two} have the same id {id:?}: set Route::id"))
    }

    fn name(&self) -> String {
        format!("{} {}", self.method.to_ascii_uppercase(), self.path)
    }

    pub(crate) fn write(self, names: &Names) -> Value {
        let contract = self.contract;
        let mut operation = json!({ "operationId": self.id });
        set(&mut operation, "summary", contract.summary.as_ref());
        set(&mut operation, "description", contract.description.as_ref());
        let tags = (!contract.tags.is_empty()).then_some(&contract.tags);
        set(&mut operation, "tags", tags);
        let deprecated = contract.deprecated.then_some(true);
        set(&mut operation, "deprecated", deprecated);

        let mut parameters = Vec::new();
        for (place, parameter) in self.parameters {
            let mut schema = parameter.schema.resolve(names);
            let description = schema.as_object_mut();
            let description = description.and_then(|schema| schema.remove("description"));
            let mut value = json!({
                "name": parameter.name,
                "in": place,
                "required": parameter.required,
                "schema": schema,
            });
            set(&mut value, "description", description);
            parameters.push(value);
        }
        // OpenAPI says these in other places, and wants them left out here.
        let own = ["accept", "content-type", "authorization"];
        let headers = contract.headers.iter();
        for header in headers.filter(|header| !own.contains(&header.name.as_str())) {
            let mut value = described(header);
            value["name"] = json!(header.name.as_str());
            value["in"] = json!("header");
            parameters.push(value);
        }
        let parameters = (!parameters.is_empty()).then_some(parameters);
        set(&mut operation, "parameters", parameters);

        // OpenAPI wants one of several, each of them complete.
        let mut ways = vec![Map::new()];
        for schemes in &contract.security {
            let with = |way: &Map<String, Value>| {
                let way = way.clone();
                schemes.iter().map(move |scheme| {
                    let mut way = way.clone();
                    way.insert(scheme.name.clone(), json!([]));
                    way
                })
            };
            ways = ways.iter().flat_map(with).collect();
        }
        let security = (!contract.security.is_empty()).then_some(ways);
        set(&mut operation, "security", security);

        let body = self.body.map(|body| {
            let content = written(vec![body], names);
            json!({ "required": true, "content": content })
        });
        set(&mut operation, "requestBody", body);
        let answers = self.answers.into_iter().map(|(status, answer)| {
            let mut value = json!({ "description": answer.description });
            let headers = answer.headers.iter();
            let headers = headers.map(|it| (it.name.as_str().to_owned(), described(it)));
            let headers: Map<_, _> = headers.collect();
            let headers = (!headers.is_empty()).then_some(headers);
            set(&mut value, "headers", headers);
            let content = written(answer.contents, names);
            let content = (!content.is_empty()).then_some(content);
            set(&mut value, "content", content);
            (status, value)
        });
        operation["responses"] = Value::Object(answers.collect());
        operation
    }
}

fn described(header: &Header) -> Value {
    json!({
        "description": header.description,
        "required": header.required,
        "schema": { "type": "string" },
    })
}

/// By media type. If there are several types for one, it is any of them.
fn written(contents: Vec<Media>, names: &Names) -> Map<String, Value> {
    let mut by_type: BTreeMap<String, Vec<Option<Value>>> = BTreeMap::new();
    for (media_type, schema) in contents {
        let schemas = by_type.entry(media_type).or_default();
        schemas.push(schema.map(|schema| schema.resolve(names)));
    }
    let written = by_type.into_iter().map(|(media_type, schemas)| {
        let schemas: Option<Vec<Value>> = schemas.into_iter().collect();
        let schema = schemas.map(|mut schemas| match schemas.len() {
            1 => schemas.remove(0),
            _ => json!({ "anyOf": schemas }),
        });
        let media = match schema {
            // The whole body is a text. That each event has one of these can be said since
            // OpenAPI 3.2 only (`itemSchema`), but their types are of use to clients.
            Some(schema) if media_type == "text/event-stream" => {
                json!({ "schema": { "type": "string" }, "x-item-schema": schema })
            }
            Some(schema) => json!({ "schema": schema }),
            None => json!({}),
        };
        (media_type, media)
    });
    written.collect()
}

/// The names of the parameters in a path, in their order.
fn names(path: &str) -> Vec<String> {
    let parts = path.split('{').skip(1);
    let names = parts.filter_map(|part| part.split_once('}'));
    let names = names.map(|(name, _)| name.trim_start_matches('*').to_owned());
    names.collect()
}

/// The path without the names of its parameters.
fn shape(path: &str) -> String {
    let parts = path.split('{').enumerate();
    let parts = parts.map(|(index, part)| match part.split_once('}') {
        Some((_, rest)) if index > 0 => format!("{{}}{rest}"),
        _ => part.to_owned(),
    });
    parts.collect()
}

/// `GET /users/{user_id}/orders` is `getUsersByUserIdOrders`.
fn id_of(method: &str, path: &str) -> String {
    let mut id = method.to_ascii_lowercase();
    for part in path.replace('{', "/{").split('/') {
        if part.starts_with('{') {
            id.push_str("By");
        }
        for word in part.split(|c: char| !c.is_ascii_alphanumeric()) {
            let mut letters = word.chars();
            id.extend(letters.next().map(|first| first.to_ascii_uppercase()));
            id.push_str(letters.as_str());
        }
    }
    id
}
