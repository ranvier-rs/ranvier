use crate::contract::{Answer, Content, Contract, TypeSchema};
use crate::{FromRequest, Json, Multipart, Path, Problem, Query, Reply, Request, Response};
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::sync::Arc;
use validator::{Validate, ValidationErrors, ValidationErrorsKind};

/// A [`Json`], [`Multipart`], [`Path`] or [`Query`] whose value also follows the rules of its type,
/// those of the crate `validator`.
///
/// If it does not, the answer is a 422 that names every field and every rule. The
/// attributes are read for the contract too: clients see that a text has at least two
/// letters.
///
/// The fields have the names that clients use, also after `serde(rename_all)`. Only one
/// with an entirely different name, by `serde(rename)`, is called as in Rust.
///
/// ```
/// use ranvier_http::{Json, NoContent, Routes, Valid};
/// use schemars::JsonSchema;
/// use serde::Deserialize;
/// use validator::Validate;
///
/// #[derive(Deserialize, JsonSchema, Validate)]
/// struct SignUp {
///     #[validate(length(min = 2, max = 40))]
///     name: String,
///     #[validate(email)]
///     mail: String,
/// }
///
/// async fn sign_up(Valid(Json(person)): Valid<Json<SignUp>>) -> NoContent {
///     println!("{} <{}>", person.name, person.mail);
///     NoContent
/// }
///
/// let routes: Routes<()> = Routes::new().post("/people", sign_up);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Valid<E>(pub E);

// The `Problem` of `refuse`, for the contract.
/// Some values do not follow the rules.
#[derive(Serialize, JsonSchema)]
struct InvalidProblem {
    /// The name of the status.
    title: String,
    /// The status.
    status: u16,
    /// What went wrong, for people.
    detail: String,
    /// Everything that is wrong.
    errors: Vec<BrokenRule>,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq, Eq, PartialOrd, Ord)]
struct BrokenRule {
    /// Where it is, as a JSON pointer: `/items/0/name`. It is empty for the whole.
    pointer: String,
    /// The rule, such as `length`.
    code: String,
    /// What is wrong, for people, if the rule says it.
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

macro_rules! checked {
    ($($outer:ident)*) => {$(
        impl<S: Send + Sync, T> FromRequest<S> for Valid<$outer<T>>
        where
            T: DeserializeOwned + JsonSchema + Validate + Send + 'static,
        {
            fn describe(contract: &mut Contract) {
                <$outer<T> as FromRequest<S>>::describe(contract);
                let schema = TypeSchema::written::<InvalidProblem>();
                let content = Content::new("application/problem+json", Some(schema));
                let answer = Answer::new(422, "a value does not follow the rules");
                contract.answers(answer.content(content));
            }

            async fn from_request(request: &mut Request, state: &Arc<S>) -> Result<Self, Response> {
                let value = $outer::<T>::from_request(request, state).await?;
                match value.0.validate() {
                    Ok(()) => Ok(Self(value)),
                    Err(errors) => Err(refuse::<T>(&errors)),
                }
            }
        }
    )*};
}
checked!(Json Multipart Path Query);

fn refuse<T: JsonSchema>(errors: &ValidationErrors) -> Response {
    let schema = TypeSchema::read::<T>().schema;
    let mut rules = Vec::new();
    collect(errors, &schema, &schema, "", &mut rules);
    // They come out of a map.
    rules.sort();
    Problem::new(422, "some values do not follow the rules")
        .with("errors", serde_json::json!(rules))
        .into_response()
}

/// `validator` knows the fields by their names in Rust. The schema has those that the
/// client knows.
fn collect(
    errors: &ValidationErrors,
    schema: &Value,
    whole: &Value,
    at: &str,
    rules: &mut Vec<BrokenRule>,
) {
    let schema = target(schema, whole);
    for (field, kind) in errors.errors() {
        let name = sent_name(field, schema);
        let below = schema["properties"].get(name).unwrap_or(&Value::Null);
        let pointer = match &**field {
            "__all__" => at.to_owned(),
            _ => format!("{at}/{}", name.replace('~', "~0").replace('/', "~1")),
        };
        match kind {
            // `serde(flatten)`: the client sees no such object.
            ValidationErrorsKind::Struct(errors) if is_flat(errors, name, schema) => {
                collect(errors, schema, whole, at, rules);
            }
            ValidationErrorsKind::Struct(errors) => {
                collect(errors, below, whole, &pointer, rules);
            }
            ValidationErrorsKind::List(items) => {
                let item = &target(below, whole)["items"];
                for (index, errors) in items {
                    collect(errors, item, whole, &format!("{pointer}/{index}"), rules);
                }
            }
            ValidationErrorsKind::Field(errors) => {
                rules.extend(errors.iter().map(|error| BrokenRule {
                    pointer: pointer.clone(),
                    code: error.code.to_string(),
                    detail: error.message.as_ref().map(ToString::to_string),
                }));
            }
        }
    }
}

/// The type itself instead of a reference to it, and the type in an option.
fn target<'a>(schema: &'a Value, whole: &'a Value) -> &'a Value {
    if let Some(ways) = schema["anyOf"].as_array() {
        let way = ways.iter().find(|way| way["type"] != "null");
        return way.map_or(schema, |way| target(way, whole));
    }
    let Some(reference) = schema["$ref"].as_str() else {
        return schema;
    };
    let target = whole.pointer(reference.trim_start_matches('#'));
    target.unwrap_or(schema)
}

/// `firstName` for `first_name`. One that was given an entirely different name cannot
/// be found, and keeps that of Rust.
fn sent_name<'a>(field: &'a str, schema: &'a Value) -> &'a str {
    let letters = |name: &str| -> String {
        let letters = name.chars().filter(|c| !matches!(c, '_' | '-'));
        letters.flat_map(char::to_lowercase).collect()
    };
    let names = schema["properties"].as_object();
    let mut names = names.into_iter().flat_map(|names| names.keys());
    let is_there = schema["properties"].get(field).is_some();
    let similar = || names.find(|name| letters(name) == letters(field));
    (!is_there)
        .then(similar)
        .flatten()
        .map_or(field, |name| name)
}

fn is_flat(errors: &ValidationErrors, name: &str, schema: &Value) -> bool {
    let is_there = |name: &str| schema["properties"].get(name).is_some();
    let mut fields = errors.errors().keys();
    !is_there(name) && fields.any(|field| is_there(sent_name(field, schema)))
}
