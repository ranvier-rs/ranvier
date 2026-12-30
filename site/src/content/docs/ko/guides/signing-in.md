---
translates: 9ac431dec3af165793457c8a6b22fce685fc59cf
title: 누가 묻는지
description: 열쇠나 cookie로 사람을 알아보고, 몇 사람만 들여보내고, 브라우저를 조심합니다
---

`ranvier-http`는 사용자가 무엇인지 모릅니다. 여러분이 handler의 인자로 한 번 말하면, 그때부터 사용자가 필요한 것은 사용자 없이
부를 수 없습니다.

예제는 휴가 신청입니다. 모두가 자기 휴가를 신청하고 관리자가 답합니다. 사람은 브라우저와 cookie로, 프로그램은 열쇠로 옵니다.

```sh
cargo run -p example-auth
curl localhost:3000/me -H 'authorization: Bearer key-of-lee'
```

## 사용자는 인자다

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

`needs`는 클라이언트가 자기를 어떤 방법으로 밝힐 수 있는지를 [계약](/ko/guides/http/#계약)에 적고, 밝히지 않으면 401이라고 적습니다.
검사하는 것마다 자기가 말한 방법 가운데 하나가 필요합니다. 방법이 다른 둘이 있으면 클라이언트에게 둘 다 필요합니다. OpenAPI
문서에서는 그 operation의 `security`가 됩니다.

`keep`은 한 요청에서 여러 번 물을 수 있는 것에 씁니다. `User`가 필요한 묶음 안에 `User`를 받는 handler가 있어도 한 번만 찾고, 같은
것을 봅니다.

더 많이 할 수 있는 사람은 다른 타입입니다.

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

`Manager`를 받는 handler는 경로가 어디에 있든 다른 사람에게는 불리지 않습니다. `require`는 묶음 전체에 같은 것을 말합니다. 파일처럼
여러분의 handler가 없는 것에도 됩니다.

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

아무도 자기 신청에 답하지 못한다는 것처럼 요청의 값에 달린 규칙은 handler의 몫입니다.

## 워크플로에서

워크플로는 `Caller`를 바랍니다. 사용자가 어떻게 `Caller`가 되는지도 한 번만 말합니다.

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

그러면 누가 시작했고 누가 답했는지가 저널에 남습니다. 누가 그래도 되는지는 워크플로가 스스로 말할 수 있습니다. 경로가 잊어도
지켜집니다.

```rust title="examples/auth/src/main.rs" items="GRANTED"
/// Nobody answers for themselves, whatever they are.
const GRANTED: Signal<bool> =
    Signal::new("granted").allow(|caller, _| caller.roles.iter().any(|role| role == "manager"));
```

[누가 무엇을 할 수 있는지](/ko/guides/people/)에 더 있습니다. 실행의 id에는 사용자의 이름이 들어 있습니다. 그러지 않으면 `easter`라는
id로 둘째로 온 사람이 이미 있다는 말을 듣거나, 자기 것이 아닌 것을 보게 됩니다.

## 브라우저의 session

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

`Cookie`는 아무 말도 하지 않으면 조심스럽습니다. script가 읽을 수 없고, HTTPS로만 가고, 다른 사이트가 시킨 요청에는 따라가지 않습니다.
예제는 session을 메모리에 둡니다. 서버가 둘 이상이거나 서버가 다시 떠도 로그인이 남아야 하면 데이터베이스에 두고, 거기에는 cookie에
든 것의 hash만 두세요.

예제에는 비밀번호가 없습니다. 여러분에게 있다면 그 일을 위해 만든 crate로 Argon2 같은 느린 hash를 만들어 저장하세요. 다른 서비스가
사람을 로그인시킨다면 OpenID Connect 같은 그 protocol의 crate를 쓰고, 마지막에 여러분의 session을 내주세요. 프로그램이 그 서비스의
토큰을 들고 온다면 [다른 서비스의 토큰](/ko/guides/tokens/)을 보세요.

## 브라우저에 필요한 것

브라우저는 다른 사람의 화면이 만든 요청에도 cookie를 딸려 보냅니다. `OwnSite::only()`는 읽기만 하는 요청이 아니면 이것을 403으로
거절합니다. 그러니 `GET`은 아무것도 바꾸면 안 됩니다. 여러분의 화면이 다른 host에 있으면 이름을 대세요:
`OwnSite::only().and("https://app.example.com")`.

`SafeHeaders::new()`는 경로와 policy의 모든 답에 브라우저를 조심시키는 header를 붙입니다. 파일이 무엇인지 추측하지 않고, 다른 화면이
여러분의 화면을 자기 안에 보이지 못하고, script는 여러분의 host에서만 옵니다. 마지막 것은 여러분의 화면에 너무 엄할 수 있고, `with`로
바꿉니다. host의 모든 주소에 HTTPS가 있게 되면 `https_only()`를 더하세요.

둘 다 가장 바깥 묶음에 두어서 모든 것을 감싸게 합니다.

## 요청이 어디에서 오는지

`ClientIp`도 인자입니다. 연결해 온 주소입니다. proxy 뒤에서는 proxy의 주소이므로, 어느 것이 여러분의 proxy인지 서버에 말하세요:
`Server::bind(address, endpoint)?.trust_proxies(["10.0.0.0/8"])?`. 그러면 `x-forwarded-for`에서 proxy가 아닌 마지막 주소를 씁니다. 그
header에는 누구나 아무것이나 쓸 수 있으므로, `trust_proxies`가 없으면 보지 않습니다. 다른 사람이 있을 수 없는 주소만 말하세요.

## 얼마나 자주

`RateLimit`은 정한 수만큼의 요청을 들이고, 그다음 요청에는 429로 답하는 policy입니다. 언제 다시 물어볼 만한지는 `retry-after`에
있습니다. 위의 route에는 둘이 있습니다.

- 로그인하는 route의 둘레에 `RateLimit::by_address(10, MINUTE)`. 열쇠를 많이 시험해 보지 못합니다. `ClientIp`를 보므로, 믿는다고
  말하지 않은 proxy 뒤에서는 모두가 같은 주소이고 한 사람이 모두를 막게 됩니다.
- 사용자가 요청하는 것들의 둘레에 `RateLimit::by(|user: &User| user.name.clone(), 300, MINUTE)`. 폭주하는 프로그램을 막습니다.

1분에 300이면 한꺼번에 300개가 올 수 있고, 그 뒤로는 0.2초마다 하나씩입니다. `RateLimit::of_all`은 모두를 합쳐서 셉니다. 누가 부르든
비싼 일에 씁니다.

프로세스마다 따로 세고 다시 뜨면 처음부터 셉니다. 셋이면 세 배까지 들어올 수 있습니다. 위의 두 경우에는 그것으로 충분합니다.
회선을 채우는 공격은 앞단에 있는 것만이 막을 수 있고, 돈을 받고 파는 횟수는 여러분의 데이터베이스에서 세어야 합니다.

사무실이나 이동통신망에서는 여러 사람이 주소 하나를 함께 씁니다. 이 한도를 너무 빠듯하게 두지 말고, 비밀번호를 지키는 것을
이 한도 하나에 맡기지 마세요. 이름마다 시도한 횟수도 세세요.

## 큰 본문

handler는 2 MiB까지 읽고, 더 크면 413입니다. `.policy(BodyLimit(20 * 1024 * 1024))`는 한 묶음의 한도를 바꿉니다. 오는 대로 읽는
`Body`에는 따로 말하지 않으면 한도가 없고, 이 policy가 있으면 그 한도를 따릅니다.
