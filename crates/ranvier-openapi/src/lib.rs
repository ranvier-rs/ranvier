//! OpenAPI 3.1 documents from the contracts of `ranvier-http` routes.
//!
//! A document says only what the routes say: there is no second place to describe
//! one, so it cannot speak of a route that does not exist. What would be wrong or
//! unclear for a client is an [error](OpenApiError).
//!
//! ```
//! use ranvier_http::{Json, Path, Routes};
//! use ranvier_openapi::OpenApi;
//!
//! async fn half(Path(number): Path<u32>) -> Json<u32> {
//!     Json(number / 2)
//! }
//!
//! let routes: Routes<()> = Routes::new().get("/half/{number}", half);
//! let document = OpenApi::new("Numbers", "1.0.0").document(&routes.contracts())?;
//! let half = &document.value()["paths"]["/half/{number}"]["get"];
//! assert_eq!(half["operationId"], "getHalfByNumber");
//! # Ok::<(), ranvier_openapi::OpenApiError>(())
//! ```

mod components;
mod document;
mod operation;
mod parameters;
#[cfg(test)]
mod tests;

pub use document::{Document, FileError};

use components::Components;
use operation::Operation;
use ranvier_http::Contract;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::fmt;

/// What a document says of the API as a whole.
#[derive(Clone, Debug)]
pub struct OpenApi {
    title: String,
    version: String,
    description: Option<String>,
}

/// Everything that keeps the routes from being described to a client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenApiError(Vec<String>);

impl fmt::Display for OpenApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "there is no document: {}", self.0.join("; "))
    }
}

impl std::error::Error for OpenApiError {}

impl OpenApi {
    /// The name of the API, and its version. That is not the version of OpenAPI.
    pub fn new(title: impl Into<String>, version: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            version: version.into(),
            description: None,
        }
    }

    /// What it is for, as Markdown.
    #[must_use]
    pub fn description(self, description: impl Into<String>) -> Self {
        Self {
            description: Some(description.into()),
            ..self
        }
    }

    /// The document of these routes, see
    /// [`Routes::contracts`](ranvier_http::Routes::contracts). Those that are
    /// [internal](Contract::internal) are not in it.
    ///
    /// # Errors
    ///
    /// If something would be wrong in it, such as two types with the same name, or a
    /// route that does not say what it answers. All of that is in the error.
    pub fn document(&self, contracts: &[Contract]) -> Result<Document, OpenApiError> {
        let mut wrong = Vec::new();
        let mut types = Components::default();
        let mut operations: Vec<Operation<'_>> = Vec::new();
        for contract in contracts.iter().filter(|it| !it.internal) {
            match Operation::read(contract, &mut types) {
                Ok(operation) => operations.push(operation),
                Err(why) => wrong.push(why),
            }
        }
        for (index, operation) in operations.iter().enumerate() {
            let before = operations[..index].iter();
            wrong.extend(before.filter_map(|other| other.clashes(operation)));
        }
        let mut schemes: BTreeMap<&str, &Value> = BTreeMap::new();
        let used = operations.iter().flat_map(|it| it.contract.security.iter());
        for scheme in used.flatten() {
            let known = schemes.entry(&scheme.name).or_insert(&scheme.definition);
            if **known != scheme.definition {
                wrong.push(format!(
                    "different security schemes are named {:?}",
                    scheme.name
                ));
            }
        }
        let types = types.finish();
        wrong.extend(types.conflicts.iter().map(|name| {
            format!(
                "different types are named {name:?}: name one of them with \
                 #[schemars(rename = \"…\")], and a generic one with \"{{T}}{name}\""
            )
        }));
        if !wrong.is_empty() {
            return Err(OpenApiError(wrong));
        }

        let mut paths: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
        for operation in operations {
            let path = paths.entry(operation.path.clone()).or_default();
            path.insert(operation.method.clone(), operation.write(&types.names));
        }
        let mut info = json!({ "title": self.title, "version": self.version });
        set(&mut info, "description", self.description.as_ref());
        // The schemas are those of 3.1: JSON Schema 2020-12.
        let mut document = json!({ "openapi": "3.1.0", "info": info, "paths": paths });
        let mut components = Map::new();
        if !types.schemas.is_empty() {
            components.insert("schemas".to_owned(), json!(types.schemas));
        }
        if !schemes.is_empty() {
            components.insert("securitySchemes".to_owned(), json!(schemes));
        }
        let components = (!components.is_empty()).then_some(components);
        set(&mut document, "components", components);
        Ok(Document(document))
    }
}

/// Leaves out what there is not.
fn set(object: &mut Value, key: &str, value: Option<impl serde::Serialize>) {
    if let Some(value) = value {
        object[key] = json!(value);
    }
}
