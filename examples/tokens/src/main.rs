//! An API for whoever another service has signed in. That service is here too, so that there
//! is something to try: it gives a token to anybody who asks.
//!
//! ```text
//! cargo run -p example-tokens
//! TOKEN=$(curl -s -X POST localhost:3001/tokens/ann)
//! curl localhost:3000/me -H "authorization: Bearer $TOKEN"
//! curl -X DELETE localhost:3000/reports -H "authorization: Bearer $TOKEN"
//! TOKEN=$(curl -s -X POST "localhost:3001/tokens/ann?scope=reports:write")
//! curl -i -X DELETE localhost:3000/reports -H "authorization: Bearer $TOKEN"
//! ```

mod issuer;
#[cfg(test)]
mod tests;

use ranvier_http::{
    Bearer, Contract, FromRequest, Json, NoContent, Problem, Reply, Request, Response, Routes,
    Server, Tokens, terminated,
};
use serde::Deserialize;
use std::error::Error;
use std::sync::Arc;
use std::time::Duration;

/// What the issuer calls this API.
const AUDIENCE: &str = "https://api.example.com";

struct App {
    tokens: Tokens,
}

impl AsRef<Tokens> for App {
    fn as_ref(&self) -> &Tokens {
        &self.tokens
    }
}

/// The claims this API needs. A token contains more than these.
#[derive(Clone, Deserialize)]
struct Claims {
    sub: String,
    #[serde(default)]
    scope: String,
}

/// A user whom the issuer has signed in.
struct User {
    id: String,
    scopes: Vec<String>,
}

impl FromRequest<App> for User {
    fn describe(contract: &mut Contract) {
        <Bearer<Claims> as FromRequest<App>>::describe(contract);
    }

    async fn from_request(request: &mut Request, app: &Arc<App>) -> Result<Self, Response> {
        let Bearer(claims) = Bearer::<Claims>::take(request, app).await?;
        let scopes = claims.scope.split_whitespace().map(str::to_owned);
        Ok(Self {
            id: claims.sub,
            scopes: scopes.collect(),
        })
    }
}

/// A user who may change the reports.
struct Writer;

impl FromRequest<App> for Writer {
    fn describe(contract: &mut Contract) {
        <User as FromRequest<App>>::describe(contract);
        contract.refuses(403, "the token is not for changing reports");
    }

    async fn from_request(request: &mut Request, app: &Arc<App>) -> Result<Self, Response> {
        let user = User::take(request, app).await?;
        if user.scopes.iter().any(|scope| scope == "reports:write") {
            return Ok(Self);
        }
        Err(Problem::new(403, "the token is not for changing reports").into_response())
    }
}

async fn me(user: User) -> Json<String> {
    Json(user.id)
}

async fn clear_reports(_: Writer) -> NoContent {
    NoContent
}

fn routes() -> Routes<App> {
    Routes::new()
        .get("/me", me)
        .delete("/reports", clear_reports)
}

/// Accepts the tokens that this issuer created for this API.
fn tokens(issuer: &str) -> Result<Tokens, reqwest::Error> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()?;
    // Your issuer lists this address as `jwks_uri` in `/.well-known/openid-configuration`.
    let keys = format!("{issuer}/keys");
    Ok(Tokens::new(issuer, AUDIENCE, move || {
        let asked = client.get(&keys).send();
        async { Ok(asked.await?.error_for_status()?.text().await?) }
    }))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error + Send + Sync>> {
    let issuer = "http://localhost:3001";
    let pretends = issuer::routes().with_state(Arc::new(issuer::Issuer::new(issuer)?));
    let pretends = Server::bind(([127, 0, 0, 1], 3001), pretends)?;

    let app = App {
        tokens: tokens(issuer)?,
    };
    let server = Server::bind(([127, 0, 0, 1], 3000), routes().with_state(Arc::new(app)))?;
    tokio::try_join!(server.run(terminated()), pretends.run(terminated()))?;
    Ok(())
}
