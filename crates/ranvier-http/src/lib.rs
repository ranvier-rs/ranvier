//! A thin HTTP server. A handler is an async function: its arguments are taken
//! out of the request, and what it returns is the response.
//!
//! ```no_run
//! use ranvier_http::{Json, Problem, Routes, Server, State};
//! use serde::{Deserialize, Serialize};
//! use std::sync::Arc;
//!
//! struct App {
//!     longest: u32,
//! }
//! #[derive(Deserialize)]
//! struct Stay {
//!     nights: u32,
//! }
//! #[derive(Serialize)]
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
//! let server = Server::bind(([127, 0, 0, 1], 8080), routes, Arc::new(App { longest: 30 }))?;
//! server.run(stop).await
//! # }
//! ```

mod body;
mod extract;
mod reply;
mod route;
mod server;
#[cfg(test)]
mod tests;

pub use body::{Body, BodyError};
pub use extract::{FromRequest, State};
pub use reply::{Json, Problem, Reply};
pub use route::{Handler, Routes};
pub use server::Server;

/// What a client sent.
pub type Request = http::Request<Body>;
/// What it gets.
pub type Response = http::Response<Body>;
