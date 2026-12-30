//! A thin HTTP server. A handler is an async function: its arguments are taken
//! out of the request, and what it returns is the response.
//!
//! ```no_run
//! use ranvier_http::{Json, Problem, Routes, Server, State};
//! use schemars::JsonSchema;
//! use serde::{Deserialize, Serialize};
//! use std::sync::Arc;
//!
//! struct App {
//!     longest: u32,
//! }
//! #[derive(Deserialize, JsonSchema)]
//! struct Stay {
//!     nights: u32,
//! }
//! #[derive(Serialize, JsonSchema)]
//! struct Offer {
//!     price: u32,
//! }
//!
//! async fn offer(State(app): State<App>, Json(stay): Json<Stay>) -> Result<Json<Offer>, Problem> {
//!     if stay.nights > app.longest {
//!         return Err(Problem::new(422, "nobody stays that long"));
//!     }
//!     Ok(Json(Offer { price: stay.nights * 80 }))
//! }
//!
//! # async fn serve(stop: impl Future<Output = ()> + Send) -> std::io::Result<()> {
//! let routes = Routes::new().post("/offers", offer);
//! let endpoint = routes.with_state(Arc::new(App { longest: 30 }));
//! let server = Server::bind(([127, 0, 0, 1], 8080), endpoint)?;
//! server.run(stop).await
//! # }
//! ```

#[cfg(feature = "bearer")]
mod bearer;
mod body;
mod client_ip;
mod contract;
mod cookies;
mod endpoint;
mod etag;
mod extract;
mod form;
mod health;
mod idempotency;
mod params;
mod patient;
mod policy;
mod rate;
mod reply;
mod route;
mod safe;
mod server;
#[cfg(feature = "websocket")]
mod socket;
mod sse;
mod stopping;
#[cfg(test)]
mod tests;
#[cfg(feature = "tls")]
mod tls;
#[cfg(feature = "validator")]
mod valid;

#[cfg(feature = "bearer")]
pub use bearer::{Bearer, TokenError, Tokens};
pub use body::{Body, BodyError};
pub use client_ip::ClientIp;
pub use contract::{Answer, Content, Contract, Header, SecurityScheme, TypeSchema};
pub use cookies::{Cookie, Cookies};
pub use endpoint::Endpoint;
pub use etag::{ETag, IfMatch};
pub use extract::{Extension, FromRequest, PageQuery, Path, Query, State};
pub use form::{File, Multipart, Part, Parts};
pub use health::{Check, CheckError, Health};
pub use idempotency::{Anybody, Claim, Claimed, Idempotency, IdempotencyMemory, IdempotencyStore};
pub use policy::{Answered, Inner, Next, Policy};
pub use rate::RateLimit;
pub use reply::{Created, Html, Json, NoContent, Page, Problem, Redirect, Reply, Status, Untyped};
pub use route::{Handler, Route, Routes};
#[cfg(feature = "websocket")]
pub use safe::AnySite;
pub use safe::{BodyLimit, OwnSite, SafeHeaders, TimeLimit};
pub use server::Server;
#[cfg(feature = "websocket")]
pub use socket::{Gone, Message, Socket, Switched, WebSocket};
pub use sse::{Event, Events, Sse};
pub use stopping::{Stopping, terminated};
#[cfg(feature = "tls")]
pub use tls::Tls;
#[cfg(feature = "validator")]
pub use valid::Valid;

/// The types of a request: methods, headers and the status of an answer.
pub use http;

/// What a client sent.
pub type Request = http::Request<Body>;
/// What it gets.
pub type Response = http::Response<Body>;
