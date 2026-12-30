---
title: Who asks
description: Know people by a key or a cookie, let only some of them in, and be careful with browsers
---

`ranvier-http` does not know what a user is. You say it once, as an argument of a handler, and from then on nothing
that needs a user can be asked without one.

The example is for days off: everybody asks for their own, and a manager answers. People come with a browser and a
cookie, programs with a key.

```sh
cargo run -p example-auth
curl localhost:3000/me -H 'authorization: Bearer key-of-lee'
```

## A user is an argument

```rust title="examples/auth/src/main.rs" items="User FromRequest:User"
/// Somebody the application knows. Whoever takes one as an argument is not called for
/// anybody else.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct User {
    name: String,
    is_manager: bool,
}

impl FromRequest<App> for User {
    fn describe(contract: &mut Contract) {
        contract.needs([SecurityScheme::cookie(SESSION), SecurityScheme::bearer()]);
    }

    /// All parts of a request see the same user.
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

`needs` says in the [contract](/guides/http/#the-contract) in which ways clients can prove who they are, and that the
answer is a 401 if they do not. Each guard needs one of its ways: of two guards with different ways, clients need both.
In the OpenAPI document this is the `security` of the operation.

`keep` is for what can be asked for more than once in the same request. A group that requires a `User` and a handler
that takes one look it up only once, and see the same one.

Somebody who may do more is another type:

```rust title="examples/auth/src/main.rs" items="Manager FromRequest:Manager"
/// A user who may answer.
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

A handler that takes a `Manager` cannot be called for anybody else, wherever its route is. `require` says it for a
whole group, also for what has no handler of yours, such as files:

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
    // Nobody can try many keys.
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

What depends on the values of a request, such as that nobody answers for themselves, is for the handler.

## In a workflow

A workflow asks for a `Caller`. How a user becomes one is said once too:

```rust title="examples/auth/src/main.rs" items="From:Caller ask"
/// Who it is for a workflow, and so for its journal.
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

The journal then says who has started it and who has answered. The workflow itself can say who may do so. This holds
even if a route forgets it:

```rust title="examples/auth/src/main.rs" items="GRANTED"
/// Nobody answers for themselves, whatever they are.
const GRANTED: Signal<bool> =
    Signal::new("granted").allow(|caller, _| caller.roles.iter().any(|role| role == "manager"));
```

[Who may do what](/guides/people/) has more on that. The id of an execution has the name of the user in it: otherwise
whoever comes second with `easter` would be told that it is taken, or be shown what is not theirs.

## A session for a browser

```rust title="examples/auth/src/main.rs" items="sign_in sign_out"
/// Changes the key for a cookie, which scripts of the page cannot read.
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

A `Cookie` is careful if you say nothing: scripts cannot read it, it goes over HTTPS only, and not along with what
other sites make the browser send. The example keeps its sessions in memory. If there is more than one server, or people
should stay signed in when it starts anew, keep them in your database, and there only the hash of what is in the cookie.

The example has no passwords. If yours has, store them with a slow hash such as Argon2, from a crate that is made for
it. If another service signs people in, take the crate for its protocol, such as OpenID Connect, and give out a session
of your own at the end. If programs come with its tokens, [Tokens of another service](/guides/tokens/) is for them.

## What browsers need

Browsers send the cookies along even if the page of somebody else has made the request. `OwnSite::only()` refuses that
with a 403, unless it only reads. So a `GET` must not change anything. If your own pages are on another host, name it:
`OwnSite::only().and("https://app.example.com")`.

`SafeHeaders::new()` puts headers on every answer of the routes and policies that tell browsers to be careful: they do not guess what a file is, no
other page shows yours in itself, and scripts come from your host only. The last one may be too strict for your pages;
`with` replaces it. Once every address of your host has HTTPS, add `https_only()`.

Both go on the outermost group, so that they are around everything.

## Where a request comes from

`ClientIp` is an argument too: the address that has connected. Behind a proxy that is the proxy, so tell the server
which ones are yours: `Server::bind(address, endpoint)?.trust_proxies(["10.0.0.0/8"])?`. It then takes the last address in `x-forwarded-for` that is none of them. Anybody can write into that header what they
like, so without `trust_proxies` it is not looked at. Name only addresses at which nobody else can be.

## How often

`RateLimit` is a policy that lets so many requests through, and answers the next one with a 429 that says in `retry-after` when to
try again. The routes above have two:

- `RateLimit::by_address(10, MINUTE)` around the one that signs in, so that nobody tries many keys. It goes by `ClientIp`: behind
  a proxy that you do not trust, everybody has the same address, and one of them locks out all.
- `RateLimit::by(|user: &User| user.name.clone(), 300, MINUTE)` around what a user can ask for, against programs that run wild.

With 300 for a minute, 300 can come at once, and then one every fifth of a second. `RateLimit::of_all` counts everybody together,
for what is expensive whoever wants it.

Each process counts for itself and begins anew when it starts, so three of them let up to three times as many through. That is
enough for these two. Against a flood that fills your line, only what is in front of you helps, and what somebody has paid
for belongs into your database.

Many people can share one address, in an office or behind a mobile network. Do not make that limit tight, and do not make it
the only one that protects a password: count what was tried for each name as well.

## Large bodies

A handler reads up to 2 MiB, and more is a 413. `.policy(BodyLimit(20 * 1024 * 1024))` says otherwise for a group, and
is also a limit for a `Body` that is read while it arrives, which has none if you say nothing.
