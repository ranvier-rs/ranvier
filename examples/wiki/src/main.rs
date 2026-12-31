//! Pages that several people change, without losing what one of them wrote.
//!
//! ```text
//! cargo run -p example-wiki
//! curl -i localhost:3000/pages -H 'content-type: application/json' -d '{"text": "Tea"}'
//! curl -i localhost:3000/pages/1 -H 'if-none-match: "1"'
//! curl -i -X PUT localhost:3000/pages/1 -H 'if-match: "1"' \
//!     -H 'content-type: application/json' -d '{"text": "Tea and milk"}'
//! ```

#[cfg(test)]
mod tests;

use ranvier_http::{
    Created, ETag, IfMatch, Json, NoContent, Path, Problem, Route, Routes, Server, State,
    terminated,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Page {
    text: String,
}

/// Every page with its version, which each change raises.
#[derive(Default)]
struct Wiki(Mutex<Vec<(u32, Page)>>);

impl Wiki {
    fn pages(&self) -> MutexGuard<'_, Vec<(u32, Page)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn nowhere() -> Problem {
    Problem::new(404, "there is no such page")
}

async fn add(State(wiki): State<Wiki>, Json(page): Json<Page>) -> (ETag, Created<Page>) {
    let mut pages = wiki.pages();
    pages.push((1, page.clone()));
    let at = format!("/pages/{}", pages.len());
    (ETag::of(1), Created::new(page).at(at))
}

async fn show(
    State(wiki): State<Wiki>,
    Path(id): Path<usize>,
) -> Result<(ETag, Json<Page>), Problem> {
    let pages = wiki.pages();
    let (version, page) = pages.get(id.wrapping_sub(1)).ok_or_else(nowhere)?;
    Ok((ETag::of(version), Json(page.clone())))
}

async fn change(
    State(wiki): State<Wiki>,
    Path(id): Path<usize>,
    seen: IfMatch,
    Json(new): Json<Page>,
) -> Result<(ETag, NoContent), Problem> {
    // Nobody else can change the page between the check and the update.
    let mut pages = wiki.pages();
    let (version, page) = pages.get_mut(id.wrapping_sub(1)).ok_or_else(nowhere)?;
    seen.is(&ETag::of(*version))?;
    *version += 1;
    *page = new;
    Ok((ETag::of(*version), NoContent))
}

fn routes() -> Routes<Wiki> {
    let one = || Route::new("/pages/{id}").refuses(404, "there is no such page");
    Routes::new()
        .post("/pages", add)
        .get(one(), show)
        .put(one(), change)
        .recommended()
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let endpoint = routes().with_state(Arc::default());
    let server = Server::bind(([127, 0, 0, 1], 3000), endpoint)?;
    Ok(server.run(terminated()).await?)
}
