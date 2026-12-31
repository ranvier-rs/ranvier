//! A shelf with books, for an HTTP API without a workflow.
//!
//! ```text
//! cargo run -p example-hello
//! curl 'localhost:3000/books?limit=2'
//! curl localhost:3000/books -H 'content-type: application/json' -d '{"title": "Ulysses"}'
//! ```

#[cfg(test)]
mod tests;

use ranvier_http::{
    Contract, Created, Event, Json, Next, NoContent, Page, PageQuery, Path, Policy, Problem, Query,
    Reply, Request, Response, Route, Routes, Server, Sse, State, Stopping, Untyped, Valid,
    terminated,
};
use ranvier_openapi::{Document, OpenApi, OpenApiError};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::sync::broadcast::{self, error::RecvError};
use tower_http::compression::CompressionLayer;
use validator::Validate;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema, Validate)]
struct Book {
    #[validate(length(min = 1, max = 200))]
    title: String,
    author: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Placed {
    id: u32,
    #[serde(flatten)]
    book: Book,
}

/// What the handlers need.
struct Shelf {
    books: Mutex<BTreeMap<u32, Book>>,
    is_closed: AtomicBool,
    news: broadcast::Sender<Placed>,
}

impl Default for Shelf {
    fn default() -> Self {
        Self {
            books: Mutex::default(),
            is_closed: AtomicBool::default(),
            news: broadcast::Sender::new(100),
        }
    }
}

impl Shelf {
    fn books(&self) -> MutexGuard<'_, BTreeMap<u32, Book>> {
        self.books.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Deserialize, JsonSchema)]
struct Search {
    /// Only the books of this author.
    author: Option<String>,
}

async fn list(
    State(shelf): State<Shelf>,
    Query(search): Query<Search>,
    page: PageQuery<100>,
) -> Result<Page<Placed>, Problem> {
    let after = page.after.map_or(Ok(0), |after| after.parse());
    let after: u32 = after.map_err(|_| Problem::new(400, "there is no such page"))?;
    let books = shelf.books();
    let by_author = |book: &Book| search.author.is_none() || book.author == search.author;
    let found = books.iter().filter(|it| *it.0 > after && by_author(it.1));
    let found = found.map(|(id, book)| Placed {
        id: *id,
        book: book.clone(),
    });
    // Fetching one more than requested shows whether there is another page.
    let mut items: Vec<_> = found.take(page.limit as usize + 1).collect();
    let has_more = items.len() > page.limit as usize;
    items.truncate(page.limit as usize);
    let next = items
        .last()
        .filter(|_| has_more)
        .map(|it| it.id.to_string());
    Ok(Page { items, next })
}

async fn place(
    State(shelf): State<Shelf>,
    Valid(Json(book)): Valid<Json<Book>>,
) -> Created<Placed> {
    let mut books = shelf.books();
    let id = books.last_key_value().map_or(1, |(id, _)| id + 1);
    books.insert(id, book.clone());
    let placed = Placed { id, book };
    // An error only means that nobody is listening.
    _ = shelf.news.send(placed.clone());
    Created::new(placed).at(format!("/books/{id}"))
}

/// Every book that is placed from now on.
async fn news(State(shelf): State<Shelf>, stopping: Stopping) -> Sse<Placed> {
    let mut news = shelf.news.subscribe();
    let news = Sse::new(async move |events| {
        loop {
            match news.recv().await {
                Ok(placed) => events.send(Event::new(placed)).await,
                // A client that reads too slowly misses some.
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => return,
            }
        }
    });
    news.until(stopping)
}

async fn show(State(shelf): State<Shelf>, Path(id): Path<u32>) -> Result<Json<Book>, Problem> {
    let book = shelf.books().get(&id).cloned();
    book.map(Json).ok_or_else(nowhere)
}

async fn take(State(shelf): State<Shelf>, Path(id): Path<u32>) -> Result<NoContent, Problem> {
    let book = shelf.books().remove(&id);
    book.map(|_| NoContent).ok_or_else(nowhere)
}

fn nowhere() -> Problem {
    Problem::new(404, "there is no such book")
}

/// Nothing is placed or taken while the shelf is closed.
struct WhileOpen;

impl Policy<Shelf> for WhileOpen {
    fn describe(&self, contract: &mut Contract) {
        contract.refuses(503, "the shelf is closed");
    }

    async fn around(&self, request: Request, shelf: &Arc<Shelf>, next: Next) -> Response {
        if shelf.is_closed.load(Ordering::Relaxed) {
            return Problem::new(503, "the shelf is closed").into_response();
        }
        next.run(request).await
    }
}

fn routes() -> Routes<Shelf> {
    let show_one = Route::new("/{id}")
        .summary("One book")
        .refuses(404, "there is no such book");
    let take_one = Route::new("/{id}")
        .summary("Takes a book away")
        .refuses(404, "there is no such book");
    let changes = Routes::new()
        .post(Route::new("/").summary("Places a book"), place)
        .delete(take_one, take)
        .policy(WhileOpen);
    let books = Routes::new()
        .get(Route::new("/").summary("The books"), list)
        .get(
            Route::new("/news").summary("Books as they are placed"),
            news,
        )
        .get(show_one, show)
        .nest("/", changes);
    Routes::new()
        .nest("/books", books)
        .layer(CompressionLayer::new())
}

/// The document from which clients are generated.
fn document() -> Result<Document, OpenApiError> {
    OpenApi::new("Shelf", "1.0.0").document(&routes().contracts())
}

/// Everything that is served, including the document itself.
fn all() -> Result<Routes<Shelf>, OpenApiError> {
    let document = document()?;
    let show = move || std::future::ready(Untyped(document.clone()));
    Ok(routes().get(Route::new("/openapi.json").internal(), show))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let endpoint = all()?.with_state(Arc::default());
    let server = Server::bind(([127, 0, 0, 1], 3000), endpoint)?;
    Ok(server.run(terminated()).await?)
}
