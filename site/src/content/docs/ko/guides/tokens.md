---
translates: 8053f02796fb3cc28bdb0941ef5a0cf8886df220
title: JWT Bearer 토큰 받기
description: OpenID Connect 같은 외부 발급자가 로그인시킨 사용자를 받아들이고, 무엇을 검증하는지 알아봅니다
---

로그인은 다른 서비스가 맡고, 프로그램은 그 서비스가 발급한 토큰을 들고 여러분의 API를 호출합니다. 토큰은
`authorization: Bearer …` 헤더에 담긴 JWT입니다. Cargo feature `bearer`를 켜면 핸들러가 `Bearer<Claims>`를 인자로 받을 수
있고, 그 핸들러는 토큰이 유효할 때만 호출됩니다.

예제에는 직접 시험해 볼 수 있도록 로그인하는 척만 하는 모의(mock) 발급자가 함께 들어 있습니다.

```sh
cargo run -p example-tokens
TOKEN=$(curl -s -X POST localhost:3001/tokens/ann)
curl localhost:3000/me -H "authorization: Bearer $TOKEN"
```

## 발급자 설정하기

```rust title="examples/tokens/src/main.rs" items="tokens App AsRef:App"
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

struct App {
    tokens: Tokens,
}

impl AsRef<Tokens> for App {
    fn as_ref(&self) -> &Tokens {
        &self.tokens
    }
}
```

발급자에게서 세 가지를 알아야 합니다.

- **발급자 식별자.** `iss`에 적힌 그대로 씁니다. 끝에 `/`가 있으면 그것까지 식별자입니다.
- **발급자가 여러분의 API에 붙인 식별자.** `aud`(대상)에 들어 있습니다. 클라이언트 ID가 아닙니다. 대상이 클라이언트 ID인
  토큰은 누가 로그인했는지를 그 클라이언트에게 알려 주는 토큰입니다. 이런 토큰을 인증 수단으로 받으면 한 애플리케이션이 다른
  애플리케이션의 사용자 행세를 할 수 있습니다.
- **키가 있는 위치.** `https://…/.well-known/openid-configuration`의 `jwks_uri`에 나와 있습니다. HTTP 클라이언트는 여러분이
  넘기므로, 프록시와 인증서는 그 클라이언트에 설정하세요. 로컬 개발 환경이 아니라면 HTTPS를 쓰세요. 키를 바꿀 수 있는 사람은 어느
  사용자로든 로그인할 수 있습니다.

## 클레임을 사용자로 바꾸기

유효한 토큰이라도 아직 여러분의 사용자는 아닙니다. 토큰에서 읽을 클레임과, 그 클레임으로 사용자를 만드는 방법을 한 번
정의해 둡니다.

```rust title="examples/tokens/src/main.rs" items="Claims User FromRequest:User"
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
```

데이터베이스에서 사용자를 찾아야 한다면 `from_request` 안에서 `sub`로 찾으세요. 이름이나 이메일 주소는 언젠가 다른 사람의 것이
될 수 있습니다. 토큰으로 무엇을 할 수 있는지(스코프)는 다른 가드가 검사합니다.

```rust title="examples/tokens/src/main.rs" items="Writer FromRequest:Writer"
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
```

그다음부터는 다른 사용자와 똑같이 다루면 됩니다. 사용자가 워크플로의 `Caller`가 되는 방법을 비롯한 나머지는
[인증과 인가](/ko/guides/signing-in/)에 있습니다.

## 검증하는 항목

- **서명:** 발급자의 키로 서명했는지 확인합니다. 알고리즘은 키가 정하고, 토큰은 정하지 못합니다. 키에 알고리즘이 적혀 있지
  않으면 RSA 키는 `RS256`이고, 타원 곡선 키는 곡선에 따라 `ES256`, `ES384`, `EdDSA`입니다. 양쪽이 함께 아는 공유 비밀(`HS256`)은
  받지 않습니다.
- **발급자와 대상:** `iss`와 `aud`가 있고 설정한 값과 일치하는지 확인합니다.
- **시각:** `exp`가 있고 지나지 않았는지, `nbf`가 있다면 지났는지 확인합니다. 시계는 1분까지 어긋나도 됩니다.
- **클레임:** 나머지 내용이 여러분의 `Claims`로 역직렬화되는지 확인합니다.

하나라도 통과하지 못하면 응답은 401이고, `www-authenticate` 헤더에는 [RFC 6750](https://www.rfc-editor.org/rfc/rfc6750)이 정한
내용이 들어갑니다. 토큰이 만료되었는지는 클라이언트에게 알려 줍니다. 클라이언트가 새 토큰을 받으면 되기 때문입니다. 그 밖의
사유는 여러분의 로그에만 `debug` 레벨로 남습니다. 라우트의 계약에도 이 401이 적힙니다.

토큰은 만료될 때까지 유효합니다. 발급자가 그 사용자를 차단했어도 마찬가지입니다. 그러니 발급자가 유효 기간이 짧은 토큰을
발급하게 하고, 그만큼 기다릴 수 없는 작업에서는 데이터베이스를 직접 확인하세요.

## 키와 키 교체

키는 첫 토큰이 도착할 때 가져오고, 10분이 지난 뒤 토큰이 오면 다시 가져옵니다. 발급자는 언제든 키를 교체할 수 있습니다. 모르는
키로 서명한 토큰이 오면 프로세스가 키를 다시 가져오지만, 위조한 토큰이 아무리 많이 와도 10초에 한 번보다 자주 가져오지는
않습니다.

발급자가 응답하지 않으면 이미 아는 키를 하루 동안 씁니다. 아는 키가 하나도 없으면 토큰이 유효한지 판단할 수 없으므로 응답은
503입니다. 401이라면 클라이언트가 유효한 토큰을 버리게 됩니다. 이 때문에 `/readyz`가 실패하게 하지는 마세요. 여러분의 다른
프로세스도 키를 가져오지 못하기는 마찬가지입니다.
