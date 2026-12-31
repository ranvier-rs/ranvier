---
translates: fd718e5df820eadc2c5451c771b3c71bd521e3b4
title: 인증과 인가
description: API 키나 세션 쿠키로 호출자를 식별하고, 일부 사용자만 라우트에 접근하게 하며, 브라우저 세션을 보호합니다
---

`ranvier-http`에는 기본 사용자 타입이 없습니다. 핸들러가 인자로 받는 타입, 즉 추출기(extractor)로 사용자 타입을 한 번
정의해 두면, 그때부터 사용자가 필요한 라우트는 사용자 없이 호출할 수 없습니다.

예제는 휴가 신청 앱입니다. 직원은 자기 휴가를 신청하고, 관리자는 신청마다 승인하거나 거절합니다. 브라우저는 세션 쿠키로,
다른 프로그램은 `Bearer` 헤더에 담은 API 키로 인증합니다.

```sh
cargo run -p example-auth
curl localhost:3000/me -H 'authorization: Bearer key-of-lee'
```

## 사용자를 인자로 받기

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

`needs`는 클라이언트가 쓸 수 있는 인증 방식을 [계약](/ko/guides/http/#계약)에 기록하고, 인증하지 못하면 401로 응답한다는 것도
기록합니다. 이렇게 신원을 확인하는 추출기를 가드(guard)라고 합니다. 클라이언트는 가드마다 그 가드의 방식 가운데 하나를
충족해야 하므로, 서로 다른 방식을 나열한 가드가 둘이면 둘 다 충족해야 합니다. OpenAPI 문서에서는 이것이 그 오퍼레이션의
`security`가 됩니다.

`keep`은 한 요청에서 여러 곳이 요구할 수 있는 값에 씁니다. 라우트 그룹이 `User`를 요구하고 그 안의 핸들러도 `User`를 받으면,
사용자는 한 번만 조회되고 둘 다 같은 값을 받습니다.

권한이 더 많은 사용자는 별도의 타입으로 만듭니다.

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

`Manager`를 받는 핸들러는 라우트가 어디에 등록되어 있든 관리자에게만 실행됩니다. `require`는 같은 검사를 라우트 그룹 전체에
적용하며, 정적 파일처럼 여러분이 작성한 핸들러가 없는 라우트에도 적용됩니다.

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

관리자가 자기 신청을 결정할 수 없다는 규칙처럼 요청의 데이터에 따라 달라지는 규칙은 핸들러에서 검사합니다.

## 워크플로에서

워크플로는 `Caller`로 호출자를 식별합니다. 사용자가 `Caller`가 되는 방법을 한 번 정의해 둡니다.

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

그러면 누가 실행을 시작했고 누가 응답했는지가 저널에 기록됩니다. 누가 응답할 수 있는지는 워크플로 자체에서도 정할 수 있고,
이 규칙은 라우트가 검사를 빠뜨려도 지켜집니다.

```rust title="examples/auth/src/main.rs" items="GRANTED"
/// Only a manager may approve. `decide` also refuses managers who approve their own request.
const GRANTED: Signal<bool> =
    Signal::new("granted").allow(|caller, _| caller.roles.iter().any(|role| role == "manager"));
```

자세한 내용은 [권한과 테넌트](/ko/guides/people/)에 있습니다. 실행 ID에는 사용자 이름이 들어 있습니다. 그렇지 않으면 두 번째로
`easter`를 신청한 사용자는 그 ID가 이미 쓰였다는 응답을 받거나, 다른 사람의 신청을 보게 됩니다.

## 브라우저 세션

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

`Cookie`의 기본값은 안전합니다. `HttpOnly`라 스크립트가 읽을 수 없고, `Secure`라 HTTPS로만 전송되며, `SameSite=Lax`라 다른
사이트가 브라우저에 보내게 한 요청에는 실리지 않습니다. 예제는 세션을 메모리에 둡니다. 서버가 둘 이상이거나 재시작한 뒤에도
로그인이 유지되어야 한다면 세션을 데이터베이스에 저장하고, 쿠키 값은 해시로만 저장하세요.

예제에는 비밀번호가 없습니다. 비밀번호를 쓴다면 비밀번호 해시 전용 크레이트로 Argon2 같은 느린 해시를 만들어 저장하세요. 다른
서비스가 로그인을 맡는다면 OpenID Connect처럼 그 서비스의 프로토콜을 다루는 크레이트를 쓰고, 로그인이 끝나면 여러분의 세션을
발급하세요. 다른 프로그램이 그 서비스의 토큰을 여러분의 API로 보낸다면 [JWT Bearer 토큰 받기](/ko/guides/tokens/)를 보세요.

## 브라우저 보안

브라우저는 다른 사이트의 페이지가 만든 요청에도 쿠키를 함께 보냅니다(사이트 간 요청 위조, CSRF). `OwnSite::only()`는 읽기만
하는 요청이 아니면 이런 요청을 403으로 거절합니다. 그러므로 `GET`은 아무것도 바꾸면 안 됩니다. 여러분의 페이지가 다른 호스트에
있다면 그 호스트를 허용하세요: `OwnSite::only().and("https://app.example.com")`.

`SafeHeaders::new()`는 자신이 감싸는 라우트와 정책의 모든 응답에 보안 헤더를 붙입니다. 브라우저는 파일의 형식을 추측하지 않고
(`x-content-type-options: nosniff`), 다른 페이지는 여러분의 페이지를 프레임 안에 보여 줄 수 없으며, 스크립트를 비롯한 리소스는
여러분의 호스트에서만 불러옵니다(`content-security-policy`). 마지막 헤더는 여러분의 페이지에 너무 엄격할 수 있으니, 그때는
`with`로 바꾸세요. 호스트의 모든 주소가 HTTPS를 제공하게 되면 HSTS를 보내는 `https_only()`를 추가하세요.

두 정책은 가장 바깥 라우트 그룹에 두어 모든 라우트를 감싸게 합니다.

## 프록시 뒤의 클라이언트 주소

`ClientIp`도 추출기입니다. 서버에 연결한 상대의 주소를 줍니다. 프록시 뒤에서는 이 주소가 프록시의 주소이므로, 어느 프록시가
여러분의 것인지 서버에 알려 주세요: `Server::bind(address, endpoint)?.trust_proxies(["10.0.0.0/8"])?`. 그러면 서버는
`x-forwarded-for`에서 그 프록시가 아닌 마지막 주소를 씁니다. 이 헤더에는 누구나 아무 값이나 쓸 수 있으므로, `trust_proxies`가
없으면 이 헤더를 보지 않습니다. 다른 사람이 쓸 수 없는 주소만 신뢰하세요.

## 요청 횟수 제한

`RateLimit`은 정해진 수만큼 요청을 받고, 그다음 요청에는 429로 응답하는 정책입니다. 언제 다시 시도하면 되는지는 `retry-after`
헤더로 알려 줍니다. 위의 라우트에는 두 가지가 있습니다.

- 로그인 라우트의 `RateLimit::by_address(10, MINUTE)`. 키를 이것저것 대입해 보지 못하게 합니다. `ClientIp`로 세므로, 신뢰한다고
  지정하지 않은 프록시 뒤에서는 모든 클라이언트의 주소가 같아져 한 사람이 모두를 막을 수 있습니다.
- 로그인한 사용자의 라우트에 둔 `RateLimit::by(|user: &User| user.name.clone(), 300, MINUTE)`. 폭주하는 프로그램을 막습니다.

1분에 300이면 클라이언트는 한꺼번에 300개를 보낼 수 있고, 그 뒤로는 0.2초마다 하나씩 보낼 수 있습니다.
`RateLimit::of_all`은 모든 클라이언트를 합쳐서 셉니다. 누가 호출하든 비용이 큰 라우트에 씁니다.

프로세스마다 따로 세고 재시작하면 0부터 다시 세므로, 프로세스가 셋이면 세 배까지 통과할 수 있습니다. 위의 두 경우에는 그것으로
충분합니다. 네트워크를 가득 채우는 공격은 앞단의 로드 밸런서나 다른 서비스만 막을 수 있고, 유료 사용량 한도는 데이터베이스에서
관리해야 합니다.

사무실이나 이동통신망에서는 여러 사용자가 주소 하나를 함께 씁니다. 이 한도를 너무 낮게 잡지 말고, 비밀번호를 이 한도 하나로만
보호하지 마세요. 사용자 이름마다 실패한 시도 횟수도 세세요.

## 요청 본문 크기

핸들러는 본문을 2 MiB까지 읽고, 그보다 크면 413으로 응답합니다. `.policy(BodyLimit(20 * 1024 * 1024))`는 라우트 그룹에 다른
한도를 정합니다. 이 정책은 도착하는 대로 읽는 `Body`에도 적용됩니다. 이 정책이 없으면 그런 `Body`에는 한도가 없습니다.
