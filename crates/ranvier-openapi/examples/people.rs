//! An API with most kinds of types, for the check in `clients/`: it makes clients of
//! the document, and asks this server with them.
//!
//! ```text
//! cargo run -p ranvier-openapi --example people -- openapi.json   # writes the document
//! cargo run -p ranvier-openapi --example people                   # serves at a free port
//! ```

use ranvier_http::{
    Created, ETag, File, IfMatch, Json, Multipart, NoContent, Page, PageQuery, Path, Problem,
    Query, Route, Routes, Server, Switched, Valid, WebSocket,
};
use ranvier_openapi::OpenApi;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::{Mutex, PoisonError};
use validator::Validate;

/// Somebody with an account.
#[derive(Clone, Serialize, Deserialize, JsonSchema, Validate)]
#[serde(rename_all = "camelCase")]
struct Person {
    id: u32,
    #[validate(length(min = 2, max = 40))]
    display_name: String,
    /// Not everybody has one.
    #[validate(email)]
    mail: Option<String>,
    /// Can be left out in a request, and is always there in an answer.
    #[serde(default)]
    roles: Vec<Role>,
    address: Address,
}

#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum Role {
    Admin,
    Member,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
struct Address {
    city: String,
    zip: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct Search {
    role: Option<Role>,
    /// Can be there several times.
    #[serde(default)]
    id: Vec<u32>,
}

/// A picture of somebody, in a form.
#[derive(Deserialize, JsonSchema)]
struct Picture {
    file: File,
    /// Where the face is.
    face: Option<Square>,
    #[serde(default)]
    names: Vec<String>,
    more: Option<File>,
}

#[derive(Deserialize, JsonSchema)]
struct Square {
    left: u32,
    top: u32,
}

/// What came of it.
#[derive(Serialize, JsonSchema)]
struct Seen {
    file: Option<String>,
    bytes: usize,
    face: Option<u32>,
    names: Vec<String>,
    more: bool,
}

/// What happened to an account.
#[derive(Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Event {
    Created { by: String },
    RoleChanged { from: Role, to: Role },
}

/// A unit, and those below it.
#[derive(Serialize, JsonSchema)]
struct Unit {
    name: String,
    below: Vec<Unit>,
}

fn person(id: u32) -> Person {
    Person {
        id,
        display_name: format!("Person {id}"),
        mail: None,
        roles: vec![Role::Member],
        address: Address {
            city: "Seoul".to_owned(),
            zip: None,
        },
    }
}

async fn list(Query(search): Query<Search>, page: PageQuery<10>) -> Page<Person> {
    let people = (1..=3).map(person);
    let people = people.filter(|it| search.id.is_empty() || search.id.contains(&it.id));
    let people = people.filter(|it| {
        search
            .role
            .as_ref()
            .is_none_or(|role| it.roles.contains(role))
    });
    Page {
        items: people.take(page.limit as usize).collect(),
        next: None,
    }
}

async fn show(Path(id): Path<u32>) -> Result<Json<Person>, Problem> {
    match id {
        1..=3 => Ok(Json(person(id))),
        _ => Err(Problem::new(404, "there is nobody with this number")),
    }
}

async fn add(Valid(Json(new)): Valid<Json<Person>>) -> Created<Person> {
    let at = format!("/people/{}", new.id);
    Created::new(new).at(at)
}

async fn remove(Path(_): Path<u32>) -> NoContent {
    NoContent
}

async fn show_face(Path(_): Path<u32>, Multipart(it): Multipart<Picture>) -> Json<Seen> {
    Json(Seen {
        file: it.file.name,
        bytes: it.file.content.len(),
        face: it.face.map(|face| face.left + face.top),
        names: it.names,
        more: it.more.is_some(),
    })
}

async fn events(Path(_): Path<u32>) -> Json<Vec<Event>> {
    let by = "setup".to_owned();
    let (from, to) = (Role::Member, Role::Admin);
    Json(vec![Event::Created { by }, Event::RoleChanged { from, to }])
}

async fn units() -> Json<Unit> {
    let below = vec![Unit {
        name: "Sales".to_owned(),
        below: vec![],
    }];
    let name = "All".to_owned();
    Json(Unit { name, below })
}

/// A note that several change.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
struct Note {
    text: String,
}

static NOTE: Mutex<(u32, String)> = Mutex::new((1, String::new()));

async fn show_note() -> (ETag, Json<Note>) {
    let (version, text) = NOTE.lock().unwrap_or_else(PoisonError::into_inner).clone();
    (ETag::of(version), Json(Note { text }))
}

async fn change_note(seen: IfMatch, Json(new): Json<Note>) -> Result<(ETag, NoContent), Problem> {
    let mut note = NOTE.lock().unwrap_or_else(PoisonError::into_inner);
    seen.is(&ETag::of(note.0))?;
    *note = (note.0 + 1, new.text);
    Ok((ETag::of(note.0), NoContent))
}

/// What is said is not in the document, but that there is one is.
async fn talk(asked: WebSocket) -> Switched {
    asked.run(async |mut socket| {
        while let Some(message) = socket.receive().await {
            _ = socket.send(message).await;
        }
    })
}

fn routes() -> Routes<()> {
    let nobody = "there is nobody with this number";
    let people = Routes::new()
        .get(
            Route::new("/").id("listPeople").summary("Lists people"),
            list,
        )
        .post(Route::new("/").id("addPerson"), add)
        .get(
            Route::new("/{id}").id("showPerson").refuses(404, nobody),
            show,
        )
        .delete(Route::new("/{id}").id("removePerson"), remove)
        .put(Route::new("/{id}/picture").id("putPicture"), show_face)
        .get("/{id}/events", events);
    Routes::new()
        .nest("/people", people)
        .get("/units", units)
        .get(Route::new("/note").id("showNote"), show_note)
        .put(Route::new("/note").id("changeNote"), change_note)
        .get(Route::new("/talk").id("talk"), talk)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let document = OpenApi::new("People", "1.0.0").document(&routes().contracts())?;
    if let Some(file) = std::env::args().nth(1) {
        return Ok(document.write_file(file)?);
    }
    let server = Server::bind(([127, 0, 0, 1], 0), routes())?;
    #[expect(clippy::print_stdout, reason = "whoever has started this reads it")]
    {
        println!("http://{}", server.address());
    }
    Ok(server.run(std::future::pending()).await?)
}
