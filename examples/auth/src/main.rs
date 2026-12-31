//! Days off: everybody asks for their own, and a manager answers. People come with a
//! browser and a cookie, programs with a key.
//!
//! ```text
//! cargo run -p example-auth
//! curl localhost:3000/me -H 'authorization: Bearer key-of-lee'
//! curl -X PUT localhost:3000/requests/easter -H 'authorization: Bearer key-of-lee' \
//!     -H 'content-type: application/json' -d '{"days": 3}'
//! curl -X PUT localhost:3000/manager/requests/lee/easter -H 'authorization: Bearer key-of-kim' \
//!     -H 'content-type: application/json' -d '{"granted": true}'
//! curl localhost:3000/requests/easter -H 'authorization: Bearer key-of-lee'
//! ```

#[cfg(test)]
mod tests;

use ranvier::{
    Answer, Caller, Client, Cx, Failure, Flow, Flows, MemoryStore, Runner, Service, Signal,
    SignalError, StartError, StoreError, Workflow,
};
use ranvier_http::{
    Contract, Cookie, Cookies, FromRequest, Json, NoContent, OwnSite, Path, Problem, RateLimit,
    Reply, Request, Response, Route, Routes, SafeHeaders, SecurityScheme, Server, State, Status,
    http, terminated,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::error::Error;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Browsers make sure that only this host has set one with such a name.
const SESSION: &str = "__Host-session";
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const MINUTE: Duration = Duration::from_secs(60);

/// A user the application knows. A handler that takes one as an argument is only called
/// for such a user.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct User {
    name: String,
    is_manager: bool,
}

struct App {
    client: Client<MemoryStore>,
    /// By the hash of their key: who reads this cannot sign in with it. A key is long
    /// and random; the password of a person would need a slow hash.
    people: HashMap<[u8; 32], User>,
    sessions: Mutex<HashMap<String, (User, Instant)>>,
}

impl App {
    fn new(client: Client<MemoryStore>, people: &[(&str, &str, bool)]) -> Self {
        let people = people.iter().map(|(key, name, is_manager)| {
            let user = User {
                name: (*name).to_owned(),
                is_manager: *is_manager,
            };
            (Sha256::digest(key).into(), user)
        });
        Self {
            client,
            people: people.collect(),
            sessions: Mutex::default(),
        }
    }

    fn with_key(&self, key: &str) -> Option<User> {
        let hash: [u8; 32] = Sha256::digest(key).into();
        self.people.get(&hash).cloned()
    }

    fn sessions(&self) -> MutexGuard<'_, HashMap<String, (User, Instant)>> {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn in_session(&self, session: &str) -> Option<User> {
        let sessions = self.sessions();
        let (user, until) = sessions.get(session)?;
        (*until > Instant::now()).then(|| user.clone())
    }
}

impl FromRequest<App> for User {
    fn describe(contract: &mut Contract) {
        contract.needs([SecurityScheme::cookie(SESSION), SecurityScheme::bearer()]);
    }

    /// Everything that handles the request sees the same user.
    fn keep(&self) -> Option<Self> {
        Some(self.clone())
    }

    async fn from_request(request: &mut Request, app: &Arc<App>) -> Result<Self, Response> {
        let header = request.headers().get(http::header::AUTHORIZATION);
        let key = header.and_then(|header| header.to_str().ok()?.strip_prefix("Bearer "));
        let user = match key {
            Some(key) => app.with_key(key),
            None => Cookies::of(request)
                .get(SESSION)
                .and_then(|session| app.in_session(session)),
        };
        user.ok_or_else(|| nobody().into_response())
    }
}

fn nobody() -> Problem {
    Problem::new(401, "sign in, or send a key")
}

/// A user who may approve.
struct Manager(User);

impl FromRequest<App> for Manager {
    fn describe(contract: &mut Contract) {
        <User as FromRequest<App>>::describe(contract);
        contract.refuses(403, "only for managers");
    }

    async fn from_request(request: &mut Request, app: &Arc<App>) -> Result<Self, Response> {
        let user = User::take(request, app).await?;
        if !user.is_manager {
            return Err(Problem::new(403, "only for managers").into_response());
        }
        Ok(Self(user))
    }
}

/// Tells the workflow, and so its journal, who the caller is.
impl From<User> for Caller {
    fn from(user: User) -> Self {
        let mut caller = Self::new(user.name);
        if user.is_manager {
            caller.roles.push("manager".to_owned());
        }
        caller
    }
}

#[derive(Deserialize, JsonSchema)]
struct SignIn {
    key: String,
}

/// Exchanges the key for a cookie, which scripts on the page cannot read.
async fn sign_in(
    State(app): State<App>,
    Json(SignIn { key }): Json<SignIn>,
) -> Result<(Cookie, Json<User>), Problem> {
    let user = app.with_key(&key).ok_or_else(nobody)?;
    let session = uuid::Uuid::new_v4().to_string();
    let mut sessions = app.sessions();
    sessions.retain(|_, (_, until)| *until > Instant::now());
    let until = Instant::now() + DAY;
    sessions.insert(session.clone(), (user.clone(), until));
    Ok((Cookie::new(SESSION, session).max_age(DAY), Json(user)))
}

async fn sign_out(State(app): State<App>, cookies: Cookies) -> (Cookie, NoContent) {
    if let Some(session) = cookies.get(SESSION) {
        app.sessions().remove(session);
    }
    (Cookie::gone(SESSION), NoContent)
}

async fn me(user: User) -> Json<User> {
    Json(user)
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
struct DaysOff {
    days: u8,
}

/// Only a manager may approve. `decide` also refuses managers who approve their own request.
const GRANTED: Signal<bool> =
    Signal::new("granted").allow(|caller, _| caller.roles.iter().any(|role| role == "manager"));

async fn write_down(
    _: Cx<()>,
    (wanted, answer): (DaysOff, Option<Answer<bool>>),
) -> Result<u8, Failure> {
    match answer {
        Some(answer) if answer.value => Ok(wanted.days),
        Some(_) => Err(Failure::refused("the manager said no")),
        None => Err(Failure::refused("nobody has answered")),
    }
}

fn days_off() -> Workflow<(), DaysOff, u8> {
    Flow::new("days-off")
        .wait_for(&GRANTED, 14 * DAY)
        .step("write-down", write_down)
        .build()
}

/// Everybody has names of their own for their requests. No user has a name with a `:`.
fn id(name: &str, request: &str) -> String {
    format!("{name}:{request}")
}

async fn ask(
    State(app): State<App>,
    user: User,
    Path(request): Path<String>,
    Json(wanted): Json<DaysOff>,
) -> Result<Status<202, NoContent>, Problem> {
    let id = id(&user.name, &request);
    let started = app.client.by(user.into());
    match started.start(&days_off(), &id, &wanted).await {
        Ok(_) => Ok(Status(NoContent)),
        Err(error @ StartError::BadId) => Err(Problem::new(400, error.to_string())),
        Err(error @ StartError::InputDiffers) => Err(Problem::new(409, error.to_string())),
        Err(error) => Err(Problem::new(503, error.to_string())),
    }
}

fn unknown(error: StoreError) -> Problem {
    match error {
        StoreError::NotFound => Problem::new(404, "there is no such request"),
        error => Problem::new(503, error.to_string()),
    }
}

#[derive(Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Standing {
    state: String,
    reason: Option<String>,
}

async fn standing(
    State(app): State<App>,
    user: User,
    Path(request): Path<String>,
) -> Result<Json<Standing>, Problem> {
    let id = id(&user.name, &request);
    let known = app.client.by(user.into()).explain(&id).await;
    let summary = known.map_err(unknown)?.summary;
    Ok(Json(Standing {
        state: summary.state.to_string(),
        reason: summary.reason,
    }))
}

#[derive(Deserialize, JsonSchema)]
struct Decision {
    granted: bool,
}

async fn decide(
    State(app): State<App>,
    Manager(manager): Manager,
    Path((name, request)): Path<(String, String)>,
    Json(Decision { granted }): Json<Decision>,
) -> Result<NoContent, Problem> {
    if manager.name == name {
        return Err(Problem::new(403, "somebody else has to answer this"));
    }
    let by = app.client.by(manager.into());
    match by.signal(&id(&name, &request), &GRANTED, &granted).await {
        Ok(()) => Ok(NoContent),
        Err(error @ SignalError::Forbidden) => Err(Problem::new(403, error.to_string())),
        Err(SignalError::Store(error)) => Err(unknown(error)),
        Err(error) => Err(Problem::new(409, error.to_string())),
    }
}

fn routes() -> Routes<App> {
    let ask_one = Route::new("/requests/{request}")
        .refuses(
            400,
            "the name of the request has a letter that cannot be there",
        )
        .refuses(409, "it was asked for something else with this name");
    let one = Route::new("/requests/{request}").refuses(404, "there is no such request");
    let decide_one = Route::new("/requests/{name}/{request}")
        .refuses(404, "there is no such request")
        .refuses(409, "it is answered already, or does not wait any more");

    let own = Routes::new()
        .get("/me", me)
        .put(ask_one, ask)
        .get(one, standing)
        .require::<User>()
        .policy(RateLimit::by(|user: &User| user.name.clone(), 300, MINUTE));
    let manager = Routes::new().put(decide_one, decide).require::<Manager>();
    // Limits how many keys anyone can try.
    let sign_in = Routes::new()
        .post("/session", sign_in)
        .policy(RateLimit::by_address(10, MINUTE));
    Routes::new()
        .nest("/", sign_in)
        .delete("/session", sign_out)
        .nest("/", own)
        .nest("/manager", manager)
        .policy(SafeHeaders::new())
        .policy(OwnSite::only())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error + Send + Sync>> {
    let client = Client::new(MemoryStore::new());
    let people = [("key-of-lee", "lee", false), ("key-of-kim", "kim", true)];
    let app = Arc::new(App::new(client.clone(), &people));
    let server = Server::bind(([127, 0, 0, 1], 3000), routes().with_state(app))?;
    let runner = Runner::new(&client, (), Flows::new().with(days_off()));

    let service = Service::new().server(server).runner(runner);
    Ok(service.run(terminated()).await?)
}
