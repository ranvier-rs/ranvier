//! What a route promises to its clients. The types that a handler reads and
//! answers with say it, and the policies on the way to it.

use crate::Problem;
use http::{HeaderName, Method, StatusCode};
use schemars::JsonSchema;
use schemars::generate::SchemaSettings;
use serde_json::json;

/// Everything that a client can know about a route.
///
/// Whoever implements [`FromRequest`](crate::FromRequest), [`Reply`](crate::Reply)
/// or [`Policy`](crate::Policy) adds what it reads and what it can answer.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Contract {
    /// Nothing if it answers every method.
    pub method: Option<Method>,
    /// Such as `/orders/{id}`, or `/files/{*rest}` for everything below.
    pub path: String,
    /// See [`Route::id`](crate::Route::id).
    pub id: Option<String>,
    /// A few words.
    pub summary: Option<String>,
    /// More of them, as Markdown.
    pub description: Option<String>,
    /// The groups it belongs to.
    pub tags: Vec<String>,
    /// Clients should not use it any more.
    pub deprecated: bool,
    /// It is not for clients, and not in the documents for them.
    pub internal: bool,
    /// What is read of the path: objects by name, lists in its order.
    pub path_params: Vec<TypeSchema>,
    /// What is read of the query.
    pub query_params: Vec<TypeSchema>,
    /// The headers that are read.
    pub headers: Vec<Header>,
    /// How clients say who they are: one of each of these.
    pub security: Vec<Vec<SecurityScheme>>,
    /// The body that is read.
    pub body: Option<Content>,
    /// What it answers.
    pub answers: Vec<Answer>,
}

/// The JSON Schema (2020-12) of a type.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TypeSchema {
    /// Nothing for a type whose schema is written in its place, such as a list, an
    /// option or a number.
    pub name: Option<String>,
    /// The schema, a document of its own.
    pub schema: serde_json::Value,
}

/// A body: its media type, and its type if that is known.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Content {
    /// Such as `application/json`.
    pub media_type: String,
    /// The type of the value in it.
    pub schema: Option<TypeSchema>,
}

/// A header of a request or of an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Header {
    /// The name.
    pub name: HeaderName,
    /// What it says.
    pub description: String,
    /// It is always there.
    pub required: bool,
}

/// One of the answers of a route.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Answer {
    /// Nothing for all that have no answer of their own.
    pub status: Option<StatusCode>,
    /// When it comes.
    pub description: String,
    /// What it may have as its body.
    pub contents: Vec<Content>,
    /// Its headers.
    pub headers: Vec<Header>,
}

/// How a client proves who it is.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct SecurityScheme {
    /// What it is called in documents.
    pub name: String,
    /// The Security Scheme Object of OpenAPI.
    pub definition: serde_json::Value,
}

impl SecurityScheme {
    /// Any one, as OpenAPI writes it.
    pub fn new(name: impl Into<String>, definition: serde_json::Value) -> Self {
        Self {
            name: name.into(),
            definition,
        }
    }

    /// `authorization: Bearer …`.
    pub fn bearer() -> Self {
        Self::new("bearer", json!({ "type": "http", "scheme": "bearer" }))
    }

    /// Something secret in the cookie with this name.
    pub fn cookie(name: &str) -> Self {
        let definition = json!({ "type": "apiKey", "in": "cookie", "name": name });
        Self::new(name, definition)
    }

    /// Something secret in the header with this name.
    pub fn header(name: &str) -> Self {
        let definition = json!({ "type": "apiKey", "in": "header", "name": name });
        Self::new(name, definition)
    }
}

impl TypeSchema {
    /// What is accepted as a `T`: a field with a default can be left out.
    pub fn read<T: JsonSchema>() -> Self {
        Self::new::<T>(SchemaSettings::default().for_deserialize())
    }

    /// What a `T` is written as: a field with a default is always there.
    pub fn written<T: JsonSchema>() -> Self {
        Self::new::<T>(SchemaSettings::default().for_serialize())
    }

    fn new<T: JsonSchema>(settings: SchemaSettings) -> Self {
        let schema = settings.into_generator().into_root_schema_for::<T>();
        Self {
            name: (!T::inline_schema()).then(|| T::schema_name().into_owned()),
            schema: schema.to_value(),
        }
    }
}

impl Content {
    /// A body of this media type.
    pub fn new(media_type: impl Into<String>, schema: Option<TypeSchema>) -> Self {
        Self {
            media_type: media_type.into(),
            schema,
        }
    }

    /// A body that is a value as JSON.
    pub fn json(schema: TypeSchema) -> Self {
        Self::new("application/json", Some(schema))
    }

    pub(crate) fn problem() -> Self {
        let schema = TypeSchema::written::<Problem>();
        Self::new("application/problem+json", Some(schema))
    }
}

impl Header {
    /// A header that may be there.
    pub fn new(name: HeaderName, description: impl Into<String>) -> Self {
        Self {
            name,
            description: description.into(),
            required: false,
        }
    }

    /// It is always there.
    #[must_use]
    pub fn required(self) -> Self {
        Self {
            required: true,
            ..self
        }
    }
}

impl Answer {
    /// An answer without a body.
    ///
    /// # Panics
    ///
    /// If `status` is not one of HTTP: 100 to 999.
    pub fn new(status: u16, description: impl Into<String>) -> Self {
        let status = StatusCode::from_u16(status);
        Self {
            status: Some(status.unwrap_or_else(|_| panic!("there is no such status"))),
            description: description.into(),
            ..Self::default()
        }
    }

    /// With this body, or with one of several.
    #[must_use]
    pub fn content(mut self, content: Content) -> Self {
        self.contents.push(content);
        self
    }

    /// With this header.
    #[must_use]
    pub fn header(mut self, header: Header) -> Self {
        self.headers.push(header);
        self
    }
}

impl Contract {
    /// It reads this body.
    ///
    /// # Panics
    ///
    /// If it reads one already: there is only one in a request.
    pub fn reads(&mut self, body: Content) {
        let method = self.method.as_ref().map_or("any method of", Method::as_str);
        assert!(
            self.body.is_none(),
            "{method} {} takes the body of the request twice",
            self.path
        );
        self.body = Some(body);
    }

    /// Whoever asks has to say who they are, in one of these ways. If they do not, or
    /// nobody knows them, the answer is a 401.
    pub fn needs(&mut self, schemes: impl IntoIterator<Item = SecurityScheme>) {
        let schemes = schemes.into_iter().collect();
        if !self.security.contains(&schemes) {
            self.security.push(schemes);
        }
        self.refuses(401, "nobody has said who asks");
    }

    /// It can give this answer. Another one with the same status is completed.
    pub fn answers(&mut self, answer: Answer) {
        let known = &mut self.answers;
        let Some(known) = known.iter_mut().find(|it| it.status == answer.status) else {
            known.push(answer);
            return;
        };
        if known.description.is_empty() {
            known.description = answer.description;
        } else if !known.description.contains(&answer.description) {
            known.description += ", or ";
            known.description += &answer.description;
        }
        for content in answer.contents {
            if !known.contents.contains(&content) {
                known.contents.push(content);
            }
        }
        for header in answer.headers {
            if known.headers.iter().all(|it| it.name != header.name) {
                known.headers.push(header);
            }
        }
    }

    /// It can answer with a [`Problem`] of this status.
    ///
    /// # Panics
    ///
    /// If `status` is not one of HTTP: 100 to 999.
    pub fn refuses(&mut self, status: u16, description: impl Into<String>) {
        self.answers(Answer::new(status, description).content(Content::problem()));
    }

    /// It can answer with a [`Problem`] of any status.
    pub(crate) fn fails(&mut self) {
        self.answers(Answer {
            description: "it did not work".to_owned(),
            contents: vec![Content::problem()],
            ..Answer::default()
        });
    }
}
