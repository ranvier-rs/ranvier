//! What a route promises to its clients.
//!
//! A route is registered with a path, or with a [`RouteSpec`] that says more
//! about it. The types a route reads and answers with are recorded from the
//! registration itself, and the types declared here are the ones the request is
//! decoded with, so a document made from the contract describes what runs.

use crate::extract::{Path, Query, parse_path_map, parse_query_str};
use crate::ingress::PathParams;
use crate::response::{HttpResponse, json_error_response};
use http::StatusCode;
use http::request::Parts;
use ranvier_core::Bus;
use schemars::JsonSchema;
use schemars::generate::SchemaSettings;
use serde::de::DeserializeOwned;
use std::borrow::Cow;
use std::sync::Arc;

/// Decodes one part of a request into the Bus, after the guards accepted it.
pub(crate) type InputDecoder =
    Arc<dyn Fn(&Parts, &mut Bus) -> Result<(), HttpResponse> + Send + Sync>;

/// The JSON Schema (2020-12) document of a type.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TypeSchema {
    /// `None` for a type whose schema is written in place, such as `Vec<T>`,
    /// `Option<T>` and primitives.
    pub name: Option<String>,
    pub schema: serde_json::Value,
}

impl TypeSchema {
    /// What `T` accepts: a field with a serde default may be left out.
    pub fn read<T: JsonSchema>() -> Self {
        Self::new::<T>(SchemaSettings::default().for_deserialize())
    }

    /// What `T` writes: a field with a serde default is always there.
    pub fn written<T: JsonSchema>() -> Self {
        Self::new::<T>(SchemaSettings::default().for_serialize())
    }

    fn new<T: JsonSchema>(settings: SchemaSettings) -> Self {
        Self {
            name: (!T::inline_schema()).then(|| T::schema_name().into_owned()),
            schema: settings
                .into_generator()
                .into_root_schema_for::<T>()
                .to_value(),
        }
    }
}

/// A body: its media type, and its type if the route knows it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ContentContract {
    pub media_type: String,
    pub schema: Option<TypeSchema>,
}

impl ContentContract {
    pub fn new(media_type: impl Into<String>, schema: Option<TypeSchema>) -> Self {
        Self {
            media_type: media_type.into(),
            schema,
        }
    }

    pub(crate) fn json(schema: Option<TypeSchema>) -> Self {
        Self::new("application/json", schema)
    }
}

/// One response of a route.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ResponseContract {
    pub status: StatusCode,
    pub description: String,
    pub content: Option<ContentContract>,
}

/// Everything a route promises besides its method, path and guards.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct RouteContract {
    pub operation_id: Option<String>,
    pub summary: Option<String>,
    pub description: Option<String>,
    pub tags: Vec<String>,
    pub deprecated: bool,
    /// Not meant for clients: health endpoints, system routes and routes marked
    /// [`internal`](RouteSpec::internal).
    pub internal: bool,
    pub path: Option<TypeSchema>,
    pub query: Option<TypeSchema>,
    pub request: Option<ContentContract>,
    pub responses: Vec<ResponseContract>,
}

impl RouteContract {
    pub(crate) fn internal() -> Self {
        Self {
            internal: true,
            ..Self::default()
        }
    }

    /// Record what the route really answers. A response declared for the same
    /// status only keeps its description.
    pub(crate) fn answers(&mut self, content: ContentContract) {
        let status = StatusCode::OK;
        match self.responses.iter_mut().find(|r| r.status == status) {
            Some(response) => response.content = Some(content),
            None => self.responses.push(ResponseContract {
                status,
                description: "Successful response".to_string(),
                content: Some(content),
            }),
        }
    }
}

/// The path of a route, with what else its clients should know.
///
/// Every method that registers a route takes one; a plain path is enough where
/// nothing needs to be added.
///
/// ```rust
/// use ranvier_http::prelude::*;
/// use serde::Deserialize;
///
/// #[derive(Deserialize, schemars::JsonSchema)]
/// struct ListUsers {
///     #[serde(default)]
///     page: u32,
///     role: Option<String>,
/// }
///
/// let spec = RouteSpec::new("/users")
///     .query::<ListUsers>()
///     .id("listUsers")
///     .summary("List users");
/// // ingress.get_json_out(spec, list_users)
/// ```
///
/// Inside the workflow, read the decoded values from the Bus:
/// `bus.read::<Query<ListUsers>>()`.
#[derive(Clone)]
pub struct RouteSpec {
    pub(crate) path: String,
    pub(crate) contract: RouteContract,
    pub(crate) inputs: Vec<InputDecoder>,
}

impl RouteSpec {
    pub fn new(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            contract: RouteContract::default(),
            inputs: Vec::new(),
        }
    }

    /// Decode the query string as `T` and put it on the Bus as [`Query<T>`].
    ///
    /// A query that does not fit answers `400` before the workflow starts. A
    /// repeated key (`id=1&id=2`) fills a `Vec`.
    pub fn query<T>(mut self) -> Self
    where
        T: DeserializeOwned + JsonSchema + Send + Sync + 'static,
    {
        self.contract.query = Some(TypeSchema::read::<T>());
        self.inputs.push(Arc::new(|parts, bus| {
            let query = parts.uri.query().unwrap_or_default();
            bus.insert_shared(Query(parse_query_str::<T>(query).map_err(bad_request)?));
            Ok(())
        }));
        self
    }

    /// Decode the `:name` segments as `T` and put them on the Bus as
    /// [`Path<T>`]. The fields of `T` have the names of the segments.
    ///
    /// A path that does not fit answers `400` before the workflow starts.
    pub fn path_params<T>(mut self) -> Self
    where
        T: DeserializeOwned + JsonSchema + Send + Sync + 'static,
    {
        self.contract.path = Some(TypeSchema::read::<T>());
        self.inputs.push(Arc::new(|parts, bus| {
            let none = PathParams::default();
            let params = parts.extensions.get::<PathParams>().unwrap_or(&none);
            let path = parse_path_map::<T>(params.as_map()).map_err(bad_request)?;
            bus.insert_shared(Path(path));
            Ok(())
        }));
        self
    }

    /// Declare another JSON response, such as the `404` of an error handler.
    ///
    /// The `200` of a `*_json_out` route is known; declaring it only sets its
    /// description.
    pub fn responds<T: JsonSchema>(
        self,
        status: StatusCode,
        description: impl Into<String>,
    ) -> Self {
        self.response(
            status,
            description,
            Some(ContentContract::json(Some(TypeSchema::written::<T>()))),
        )
    }

    /// Declare a response with another body, or without one.
    pub fn response(
        mut self,
        status: StatusCode,
        description: impl Into<String>,
        content: Option<ContentContract>,
    ) -> Self {
        self.contract.responses.retain(|r| r.status != status);
        self.contract.responses.push(ResponseContract {
            status,
            description: description.into(),
            content,
        });
        self
    }

    /// The name of the operation, which client generators use for functions.
    /// Without one it is derived from method and path.
    pub fn id(mut self, operation_id: impl Into<String>) -> Self {
        self.contract.operation_id = Some(operation_id.into());
        self
    }

    pub fn summary(mut self, summary: impl Into<String>) -> Self {
        self.contract.summary = Some(summary.into());
        self
    }

    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.contract.description = Some(description.into());
        self
    }

    /// Group the operation with others. Can be called more than once.
    pub fn tag(mut self, tag: impl Into<String>) -> Self {
        self.contract.tags.push(tag.into());
        self
    }

    pub fn deprecated(mut self) -> Self {
        self.contract.deprecated = true;
        self
    }

    /// Leave the route out of documents for clients.
    pub fn internal(mut self) -> Self {
        self.contract.internal = true;
        self
    }

    pub(crate) fn under(mut self, prefix: &str) -> Self {
        self.path.insert_str(0, prefix);
        self
    }
}

impl std::fmt::Debug for RouteSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RouteSpec")
            .field("path", &self.path)
            .field("contract", &self.contract)
            .finish_non_exhaustive()
    }
}

impl From<&str> for RouteSpec {
    fn from(path: &str) -> Self {
        Self::new(path)
    }
}

impl From<String> for RouteSpec {
    fn from(path: String) -> Self {
        Self::new(path)
    }
}

impl From<&String> for RouteSpec {
    fn from(path: &String) -> Self {
        Self::new(path)
    }
}

impl From<Cow<'_, str>> for RouteSpec {
    fn from(path: Cow<'_, str>) -> Self {
        Self::new(path)
    }
}

fn bad_request(error: crate::extract::ExtractError) -> HttpResponse {
    json_error_response(StatusCode::BAD_REQUEST, error.to_string())
}
