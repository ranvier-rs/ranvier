//! Builds an OpenAPI 3.1 document from the routes of a `ranvier-http` ingress.
//!
//! The document says only what the routes themselves say: the types they decode
//! and answer with, and what their [`RouteSpec`](ranvier_http::RouteSpec)
//! declares. There is no second place to describe an operation, so the document
//! cannot name a route that does not exist. What would make it wrong or
//! ambiguous for a client is an error, see [`OpenApiProblem`].

mod components;
mod document;
mod parameters;

pub use document::{DocumentFileError, OpenApiDocument};

use components::{Components, Direction, Pending};
use http::Method;
use parameters::{Parameter, parameters};
use ranvier_http::{
    ContentContract, ErrorBody, HttpIngress, HttpRouteDescriptor, ProblemDetail, TypeSchema,
};
use schemars::JsonSchema;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// What keeps a document from describing the routes to a client.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum OpenApiProblem {
    /// Different types share this name. Rename one with
    /// `#[schemars(rename = "...")]`. The name of a generic type does not have
    /// its parameters unless it asks for them: `rename = "{T}Page"`.
    TypeNameConflict { name: String },
    /// Client generators name functions after the operation id. Set another
    /// with `RouteSpec::id`.
    DuplicateOperationId { id: String },
    /// Only the first of these routes ever runs.
    DuplicateOperation { operation: String },
    /// Paths that differ only in the names of their parameters. OpenAPI does not
    /// allow them; use one name.
    AmbiguousPaths { first: String, second: String },
    /// The type of the path parameters has other names than the path.
    PathMismatch { operation: String },
    /// A field that does not fit a query string or path, such as a struct.
    /// Without a field, the type is not a struct.
    UnsupportedParameter {
        operation: String,
        field: Option<String>,
    },
    /// A guard names a security scheme the document does not define.
    UndefinedSecurityScheme { name: String },
}

impl std::fmt::Display for OpenApiProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TypeNameConflict { name } => write!(
                f,
                "different types are named `{name}`; name them with #[schemars(rename = \"...\")], \
                 a generic type with \"{{T}}{name}\""
            ),
            Self::DuplicateOperationId { id } => write!(f, "operation id `{id}` is not unique"),
            Self::DuplicateOperation { operation } => {
                write!(f, "`{operation}` is registered more than once")
            }
            Self::AmbiguousPaths { first, second } => {
                write!(f, "`{first}` and `{second}` are the same path")
            }
            Self::PathMismatch { operation } => write!(
                f,
                "the path parameter type of `{operation}` has other names than the path"
            ),
            Self::UnsupportedParameter {
                operation,
                field: Some(field),
            } => write!(f, "`{field}` of `{operation}` cannot be a parameter"),
            Self::UnsupportedParameter {
                operation,
                field: None,
            } => write!(f, "a parameter type of `{operation}` is not a struct"),
            Self::UndefinedSecurityScheme { name } => {
                write!(f, "security scheme `{name}` is not defined")
            }
        }
    }
}

/// Every [`OpenApiProblem`] of a document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenApiError {
    pub problems: Vec<OpenApiProblem>,
}

impl std::fmt::Display for OpenApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OpenAPI document: ")?;
        for (index, problem) in self.problems.iter().enumerate() {
            write!(f, "{}{problem}", if index > 0 { "; " } else { "" })?;
        }
        Ok(())
    }
}

impl std::error::Error for OpenApiError {}

/// How a client proves who it is: an OpenAPI Security Scheme Object.
#[derive(Clone, Debug, PartialEq)]
pub struct SecurityScheme(Value);

impl SecurityScheme {
    /// `Authorization: Bearer` with a JWT.
    pub fn bearer() -> Self {
        Self(json!({ "type": "http", "scheme": "bearer", "bearerFormat": "JWT" }))
    }

    /// A credential in the cookie `name`.
    pub fn cookie(name: impl Into<String>) -> Self {
        Self(json!({ "type": "apiKey", "in": "cookie", "name": name.into() }))
    }

    /// A credential in the request header `name`.
    pub fn header(name: impl Into<String>) -> Self {
        Self(json!({ "type": "apiKey", "in": "header", "name": name.into() }))
    }

    /// Any other scheme, as OpenAPI writes it.
    pub fn from_value(scheme: Value) -> Self {
        Self(scheme)
    }
}

/// Collects the routes and what they do not know about the API as a whole.
#[derive(Clone, Debug)]
pub struct OpenApiGenerator {
    routes: Vec<HttpRouteDescriptor>,
    title: String,
    version: String,
    description: Option<String>,
    security_schemes: BTreeMap<String, SecurityScheme>,
    errors: Option<ContentContract>,
}

impl OpenApiGenerator {
    pub fn from_ingress<R>(ingress: &HttpIngress<R>) -> Self
    where
        R: Clone + Send + Sync + 'static,
    {
        Self::from_descriptors(ingress.route_descriptors())
    }

    pub fn from_descriptors(routes: Vec<HttpRouteDescriptor>) -> Self {
        Self {
            routes,
            title: "Ranvier API".to_string(),
            version: "0.1.0".to_string(),
            description: None,
            security_schemes: BTreeMap::new(),
            errors: None,
        }
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    pub fn version(mut self, version: impl Into<String>) -> Self {
        self.version = version.into();
        self
    }

    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Define `bearerAuth`, the scheme `AuthGuard::bearer` names.
    pub fn with_bearer_auth(self) -> Self {
        self.with_security_scheme("bearerAuth", SecurityScheme::bearer())
    }

    /// Define `cookieAuth`, the scheme `AuthGuard::from_cookie` names.
    pub fn with_cookie_auth(self, cookie_name: impl Into<String>) -> Self {
        self.with_security_scheme("cookieAuth", SecurityScheme::cookie(cookie_name))
    }

    /// Define a scheme that guards name, such as with
    /// `AuthGuard::with_security_scheme`.
    pub fn with_security_scheme(mut self, name: impl Into<String>, scheme: SecurityScheme) -> Self {
        self.security_schemes.insert(name.into(), scheme);
        self
    }

    /// Say that every other status is answered with a JSON `T`, which becomes
    /// the `default` response of each operation.
    ///
    /// The framework itself answers with [`ErrorBody`]. Use another type if the
    /// error handlers of the routes or a layer write one.
    pub fn with_errors<T: JsonSchema>(self) -> Self {
        self.with_error_content("application/json", TypeSchema::written::<T>())
    }

    /// [`with_errors`](Self::with_errors) for the errors of the framework.
    pub fn with_framework_errors(self) -> Self {
        self.with_errors::<ErrorBody>()
    }

    /// [`with_errors`](Self::with_errors) for an API whose error handlers and
    /// layers answer with RFC 9457 problem details.
    pub fn with_problem_detail_errors(self) -> Self {
        self.with_error_content(
            "application/problem+json",
            TypeSchema::written::<ProblemDetail>(),
        )
    }

    fn with_error_content(mut self, media_type: &str, schema: TypeSchema) -> Self {
        self.errors = Some(ContentContract::new(media_type, Some(schema)));
        self
    }

    /// Build the document, or say everything that is wrong with it.
    pub fn build(self) -> Result<OpenApiDocument, OpenApiError> {
        let mut types = Components::default();
        let mut problems = BTreeSet::new();
        let mut operations = Vec::new();
        let mut ids = BTreeSet::new();
        let mut keys = BTreeSet::new();
        let mut paths_by_shape: BTreeMap<String, String> = BTreeMap::new();

        for route in self.routes.iter().filter(|r| !r.contract().internal) {
            let operation = Operation::read(route, self.errors.as_ref(), &mut types, &mut problems);
            if !ids.insert(operation.id.clone()) {
                problems.insert(OpenApiProblem::DuplicateOperationId {
                    id: operation.id.clone(),
                });
            }
            if !keys.insert((operation.path.clone(), route.method().clone())) {
                problems.insert(OpenApiProblem::DuplicateOperation {
                    operation: label(route),
                });
            }
            let first = paths_by_shape
                .entry(shape(&operation.path))
                .or_insert_with(|| operation.path.clone());
            if *first != operation.path {
                problems.insert(OpenApiProblem::AmbiguousPaths {
                    first: first.clone(),
                    second: operation.path.clone(),
                });
            }
            for name in &operation.security {
                if !self.security_schemes.contains_key(name) {
                    problems.insert(OpenApiProblem::UndefinedSecurityScheme { name: name.clone() });
                }
            }
            operations.push((route, operation));
        }

        let types = types.finish();
        problems.extend(
            types
                .conflicts
                .into_iter()
                .map(|name| OpenApiProblem::TypeNameConflict { name }),
        );
        if !problems.is_empty() {
            return Err(OpenApiError {
                problems: problems.into_iter().collect(),
            });
        }

        let mut paths: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
        for (route, operation) in operations {
            let method = route.method().as_str().to_ascii_lowercase();
            paths
                .entry(operation.path.clone())
                .or_default()
                .insert(method, operation.write(route, &types.names));
        }
        let mut info = json!({ "title": self.title, "version": self.version });
        set(&mut info, "description", self.description);
        let mut components = json!({});
        if !types.schemas.is_empty() {
            components["schemas"] = json!(types.schemas);
        }
        if !self.security_schemes.is_empty() {
            let schemes = self
                .security_schemes
                .into_iter()
                .map(|(name, s)| (name, s.0));
            components["securitySchemes"] = Value::Object(schemes.collect());
        }
        // 3.1 takes JSON Schema 2020-12 as schemars writes it.
        let mut document = json!({ "openapi": "3.1.0", "info": info, "paths": paths });
        if components != json!({}) {
            document["components"] = components;
        }
        Ok(OpenApiDocument(document))
    }
}

/// An operation whose types wait for their component names.
struct Operation {
    path: String,
    id: String,
    path_parameters: Vec<Parameter>,
    query_parameters: Vec<Parameter>,
    request: Option<Content>,
    responses: BTreeMap<String, (String, Option<Content>)>,
    security: BTreeSet<String>,
}

struct Content {
    media_type: String,
    schema: Option<Pending>,
}

type Names = BTreeMap<components::Identity, String>;

impl Operation {
    fn read(
        route: &HttpRouteDescriptor,
        errors: Option<&ContentContract>,
        types: &mut Components,
        problems: &mut BTreeSet<OpenApiProblem>,
    ) -> Self {
        let contract = route.contract();
        let (path, names) = openapi_path(route.path_pattern());
        let mut read_parameters = |source: &Option<TypeSchema>, types: &mut Components| {
            let source = source.as_ref()?;
            match parameters(source, types) {
                Ok(parameters) => Some(parameters),
                Err(field) => {
                    problems.insert(OpenApiProblem::UnsupportedParameter {
                        operation: label(route),
                        field,
                    });
                    None
                }
            }
        };
        let query_parameters = read_parameters(&contract.query, types).unwrap_or_default();
        let declared = read_parameters(&contract.path, types);
        let path_parameters = match declared {
            Some(declared) => {
                let given: BTreeSet<&String> = declared.iter().map(|p| &p.name).collect();
                if given != names.iter().collect() {
                    problems.insert(OpenApiProblem::PathMismatch {
                        operation: label(route),
                    });
                }
                // In the order of the path, which generated functions keep.
                let mut declared = declared;
                declared.sort_by_key(|p| names.iter().position(|name| *name == p.name));
                declared
            }
            None => names
                .into_iter()
                .map(|name| Parameter {
                    name,
                    required: true,
                    schema: Pending::of(json!({ "type": "string" })),
                })
                .collect(),
        };

        let mut content = |content: &ContentContract, direction| Content {
            media_type: content.media_type.clone(),
            schema: content.schema.as_ref().map(|s| types.add(s, direction)),
        };
        let request = contract
            .request
            .as_ref()
            .map(|body| content(body, Direction::Request));
        let mut responses: BTreeMap<_, _> = contract
            .responses
            .iter()
            .map(|response| {
                let body = response
                    .content
                    .as_ref()
                    .map(|body| content(body, Direction::Response));
                (
                    response.status.as_u16().to_string(),
                    (response.description.clone(), body),
                )
            })
            .collect();
        if !responses.keys().any(|status| status.starts_with('2')) {
            responses.insert("200".to_string(), ("Successful response".to_string(), None));
        }
        if let Some(errors) = errors {
            let body = content(errors, Direction::Response);
            responses.insert("default".to_string(), ("Error".to_string(), Some(body)));
        }

        Self {
            id: contract
                .operation_id
                .clone()
                .unwrap_or_else(|| derived_id(route.method(), route.path_pattern())),
            path,
            path_parameters,
            query_parameters,
            request,
            responses,
            security: route
                .guard_descriptors()
                .iter()
                .filter_map(|guard| guard.security_scheme_hint())
                .map(ToOwned::to_owned)
                .collect(),
        }
    }

    fn write(self, route: &HttpRouteDescriptor, names: &Names) -> Value {
        let contract = route.contract();
        let mut operation = json!({ "operationId": self.id });
        set(&mut operation, "summary", contract.summary.clone());
        set(&mut operation, "description", contract.description.clone());
        set(
            &mut operation,
            "tags",
            (!contract.tags.is_empty()).then_some(&contract.tags),
        );
        set(
            &mut operation,
            "deprecated",
            contract.deprecated.then_some(true),
        );

        let located = |location: &str, parameters: Vec<Parameter>| {
            parameters
                .into_iter()
                .map(|parameter| {
                    let mut schema = parameter.schema.resolve(names);
                    let description = schema
                        .as_object_mut()
                        .and_then(|schema| schema.remove("description"));
                    let mut value = json!({
                        "name": parameter.name,
                        "in": location,
                        "required": location == "path" || parameter.required,
                        "schema": schema,
                    });
                    set(&mut value, "description", description);
                    value
                })
                .collect::<Vec<_>>()
        };
        let mut parameters = located("path", self.path_parameters);
        parameters.extend(located("query", self.query_parameters));
        set(
            &mut operation,
            "parameters",
            (!parameters.is_empty()).then_some(parameters),
        );

        let write_content = |content: Content| {
            let media = match content.schema {
                Some(schema) => json!({ "schema": schema.resolve(names) }),
                None => json!({}),
            };
            Value::Object(Map::from_iter([(content.media_type, media)]))
        };
        set(
            &mut operation,
            "requestBody",
            self.request
                .map(|body| json!({ "required": true, "content": write_content(body) })),
        );
        operation["responses"] = self
            .responses
            .into_iter()
            .map(|(status, (description, body))| {
                let mut response = json!({ "description": description });
                set(&mut response, "content", body.map(write_content));
                (status, response)
            })
            .collect::<Map<_, _>>()
            .into();
        // All schemes in one requirement: every guard has to accept.
        if !self.security.is_empty() {
            let requirement: Map<_, _> =
                self.security.into_iter().map(|s| (s, json!([]))).collect();
            operation["security"] = json!([requirement]);
        }
        operation
    }
}

fn set(object: &mut Value, key: &str, value: Option<impl serde::Serialize>) {
    if let Some(value) = value {
        object[key] = json!(value);
    }
}

fn label(route: &HttpRouteDescriptor) -> String {
    format!("{} {}", route.method(), route.path_pattern())
}

/// `/users/:id` as `/users/{id}`, with the names of its parameters.
fn openapi_path(pattern: &str) -> (String, Vec<String>) {
    let mut names = Vec::new();
    let segments: Vec<String> = segments(pattern)
        .map(|segment| match parameter_name(segment) {
            Some(name) => {
                names.push(name.to_string());
                format!("{{{name}}}")
            }
            None => segment.to_string(),
        })
        .collect();
    (format!("/{}", segments.join("/")), names)
}

fn segments(pattern: &str) -> impl Iterator<Item = &str> {
    pattern.split('/').filter(|segment| !segment.is_empty())
}

fn parameter_name(segment: &str) -> Option<&str> {
    segment
        .strip_prefix([':', '*'])
        .filter(|name| !name.is_empty())
}

/// The path without the names of its parameters.
fn shape(path: &str) -> String {
    segments(path)
        .map(|segment| {
            if segment.starts_with('{') {
                "{}"
            } else {
                segment
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// `GET /users/:user_id/orders` is `getUsersByUserIdOrders`.
fn derived_id(method: &Method, pattern: &str) -> String {
    let mut id = method.as_str().to_ascii_lowercase();
    for segment in segments(pattern) {
        let name = parameter_name(segment);
        if name.is_some() {
            id.push_str("By");
        }
        for word in name
            .unwrap_or(segment)
            .split(|c: char| !c.is_ascii_alphanumeric())
        {
            let mut characters = word.chars();
            id.extend(characters.next().map(|c| c.to_ascii_uppercase()));
            id.push_str(characters.as_str());
        }
    }
    id
}

pub mod prelude {
    pub use crate::{OpenApiDocument, OpenApiError, OpenApiGenerator, SecurityScheme};
}
