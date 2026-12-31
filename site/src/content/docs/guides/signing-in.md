---
title: Authentication and authorization
description: Identify callers by an API key or a session cookie, restrict routes to some of them, and protect browser sessions
---

`ranvier-http` has no built-in user type. You define your own once, as a type that a handler takes as an argument (an
extractor), and from then on no route that needs a user can be called without one.

The example is a time-off app: employees request their own days off, and a manager approves or denies each request.
Browsers authenticate with a session cookie, and other programs with an API key in a `Bearer` header.

```sh
cargo run -p example-auth
curl localhost:3000/me -H 'authorization: Bearer key-of-lee'
```

## The user as an argument

```rust title="examples/auth/src/main.rs" items="User FromRequest:User"
/// A user the application knows. A handler that takes one as an argument is only called
/// for such a user.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct User {
    name: String,
    is_manager: bool,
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
```

`needs` records in the [contract](/guides/http/#the-contract) which authentication schemes clients can use, and that the
response is a 401 if they use none. An extractor that checks identity in this way is a guard. A client must satisfy one
scheme of each guard, so with two guards that list different schemes, it needs both. In the OpenAPI document this
becomes the operation's `security`.

`keep` is for values that more than one part of a request may ask for. If a group requires a `User` and its handler also
takes one, the user is looked up only once, and both get the same value.

A user with more permissions is a separate type:

```rust title="examples/auth/src/main.rs" items="Manager FromRequest:Manager"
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
```

A handler that takes a `Manager` runs only for managers, wherever its route is mounted. `require` applies the same check
to a whole group, including routes that have no handler of yours, such as static files:

```rust title="examples/auth/src/main.rs" items="routes"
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
```

Rules that depend on the data of a request, such as that managers cannot decide their own requests, belong in the
handler.

## In a workflow

A workflow identifies who calls it by a `Caller`. Define once how a user becomes one:

```rust title="examples/auth/src/main.rs" items="From:Caller ask"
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
```

The journal then records who started the execution and who answered it. The workflow itself can also specify who may
answer, and that rule holds even if a route forgets to check:

```rust title="examples/auth/src/main.rs" items="GRANTED"
/// Only a manager may approve. `decide` also refuses managers who approve their own request.
const GRANTED: Signal<bool> =
    Signal::new("granted").allow(|caller, _| caller.roles.iter().any(|role| role == "manager"));
```

[Permissions and tenants](/guides/people/) has more on this. The execution ID includes the user's name. Otherwise, a
second user who asks for `easter` would be told that the ID is taken, or would see somebody else's request.

## Browser sessions

```rust title="examples/auth/src/main.rs" items="sign_in sign_out"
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
```

A `Cookie` has safe defaults: it is `HttpOnly` (scripts cannot read it), `Secure` (sent over HTTPS only), and
`SameSite=Lax` (not sent with requests that other sites make the browser send). The example keeps its sessions in
memory. If you run more than one server, or users should stay signed in after a restart, store the sessions in your
database, and store only a hash of the cookie value.

The example has no passwords. If your application has them, store them with a slow hash such as Argon2, using a crate
made for password hashing. If another service handles sign-in, use a crate for its protocol, such as OpenID Connect,
and issue a session of your own once the user has signed in. If programs send that service's tokens to your API, see
[Accepting JWT bearer tokens](/guides/tokens/).

## Browser security

Browsers send cookies even with requests that a page of another site has made (cross-site request forgery, or CSRF).
`OwnSite::only()` refuses such requests with a 403, unless they only read. So a `GET` must never change anything. If
your own pages are on another host, allow it: `OwnSite::only().and("https://app.example.com")`.

`SafeHeaders::new()` adds security headers to every response of its routes and policies: browsers do not guess the type
of a file (`x-content-type-options: nosniff`), no other page can show yours in a frame, and scripts and other resources
load only from your host (`content-security-policy`). That last header may be too strict for your pages; replace it
with `with`. Once every address of your host serves HTTPS, add `https_only()`, which sends HSTS.

Put both on the outermost group, so that they cover every route.

## Client addresses behind a proxy

`ClientIp` is an extractor too: the address of the peer that has connected. Behind a proxy, that is the proxy's
address, so tell the server which proxies are yours: `Server::bind(address, endpoint)?.trust_proxies(["10.0.0.0/8"])?`.
The server then takes the last address in `x-forwarded-for` that is not one of them. Anybody can write anything into
that header, so without `trust_proxies` it is ignored. Trust only addresses that nobody else can use.

## Rate limiting

`RateLimit` is a policy that allows a set number of requests and answers the next one with a 429, whose `retry-after`
header says when to try again. The routes above have two:

- `RateLimit::by_address(10, MINUTE)` on the sign-in route, so that nobody can try many keys. It counts by `ClientIp`:
  behind a proxy you have not marked as trusted, every client has the same address, and one of them can lock out all.
- `RateLimit::by(|user: &User| user.name.clone(), 300, MINUTE)` on the routes of signed-in users, against programs that run wild.

With 300 per minute, a client can send 300 requests at once, and then one every 0.2 seconds. `RateLimit::of_all`
counts all clients together, for routes that are expensive no matter who calls them.

Each process counts on its own and starts from zero when it restarts, so three processes let up to three times as many
requests through. That is enough for these two cases. Only your load balancer or another service in front can stop a
flood that fills your network, and paid quotas belong in your database.

Many users can share one address, in an office or on a mobile network. Do not set that limit too low, and do not make
it the only protection for a password: also count the failed attempts for each user name.

## Request body size

A handler reads a body of up to 2 MiB, and a larger one gets a 413. `.policy(BodyLimit(20 * 1024 * 1024))` sets
another limit for a group. It also limits a `Body` that is read as it arrives, which otherwise has no limit.
