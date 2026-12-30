---
translates: 0120a48c9e410444f697edc3e0d5c0707b10b93d
title: 다른 서비스의 토큰
description: OpenID Connect 같은 발급자가 로그인시킨 사람을 들이고, 무엇을 확인하는지 알기
---

다른 서비스가 사람을 로그인시키고, 프로그램이 그 서비스의 토큰을 들고 여러분의 API로 옵니다. 토큰은 `authorization: Bearer …`에 든
JWT입니다. feature `bearer`를 켜면 `Bearer<Claims>`가 인자가 됩니다. 토큰이 유효할 때만 handler가 불립니다.

예제에는 시험해 볼 수 있도록 로그인시키는 시늉만 하는 서비스가 함께 들어 있습니다.

```sh
cargo run -p example-tokens
TOKEN=$(curl -s -X POST localhost:3001/tokens/ann)
curl localhost:3000/me -H "authorization: Bearer $TOKEN"
```

## 누구의 토큰인지

```rust title="examples/tokens/src/main.rs" items="tokens App AsRef:App"
/// The tokens of this issuer that are for this API.
fn tokens(issuer: &str) -> Result<Tokens, reqwest::Error> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()?;
    // Yours says in `/.well-known/openid-configuration` where it has them: `jwks_uri`.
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

토큰을 내는 서비스에서 세 가지를 알아야 합니다.

- **그 서비스의 이름.** `iss`에 든 그대로입니다. 끝에 `/`가 있으면 그것도 이름입니다.
- **그 서비스가 여러분의 API를 부르는 이름.** `aud`에 있습니다. client의 id가 아닙니다. client의 id가 `aud`인 토큰은 누가
  로그인했는지를 그 client에게 알리는 것입니다. 그것을 열쇠로 받으면 한 응용이 다른 응용의 사용자 행세를 할 수 있습니다.
- **열쇠가 있는 곳.** `https://…/.well-known/openid-configuration`의 `jwks_uri`입니다. HTTP client는 여러분이 가져오므로, proxy와
  인증서는 그 client에 설정합니다. 자기 컴퓨터가 아니라면 HTTPS를 쓰세요. 열쇠를 바꿀 수 있는 사람은 누구로든 로그인할 수 있습니다.

## 누구인지

토큰은 아직 여러분의 사용자가 아닙니다. 토큰에서 무엇을 읽고 거기에서 사용자가 어떻게 나오는지 한 번 말해 둡니다.

```rust title="examples/tokens/src/main.rs" items="Claims User FromRequest:User"
/// What this API needs of a token. There is more in it.
#[derive(Clone, Deserialize)]
struct Claims {
    sub: String,
    #[serde(default)]
    scope: String,
}

/// Somebody the issuer has signed in.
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

데이터베이스에서 찾아야 한다면 여기에서 `sub`로 찾으세요. 이름이나 이메일 주소는 언젠가 다른 사람의 것이 될 수 있습니다. 토큰으로
무엇을 해도 되는지는 또 하나의 guard입니다.

```rust title="examples/tokens/src/main.rs" items="Writer FromRequest:Writer"
/// Somebody who may change the reports.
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

그다음은 다른 사용자와 같습니다. 워크플로의 `Caller`가 되는 방법을 포함한 나머지는 [누가 묻는지](/ko/guides/signing-in/)에 있습니다.

## 무엇을 확인하는지

- 발급자의 열쇠로 서명했는지. 어느 알고리즘인지는 열쇠가 정하고, 토큰은 정하지 못합니다. 열쇠에 알고리즘이 적혀 있지 않으면 RSA는
  `RS256`이고, 타원 곡선 열쇠는 곡선에 따라 `ES256`, `ES384`, `EdDSA`입니다. 양쪽이 함께 아는 비밀(`HS256`)은 받지 않습니다.
- `iss`와 `aud`가 있고 맞는지.
- `exp`가 있고 지나지 않았는지, `nbf`가 있다면 지났는지. 시계는 1분까지 달라도 됩니다.
- 나머지가 여러분의 `Claims`에 맞는지.

하나라도 틀리면 401이고, `www-authenticate`에는 [RFC 6750](https://www.rfc-editor.org/rfc/rfc6750)이 정한 것이 들어갑니다. 토큰이
만료된 것은 client에게 알립니다. 새로 받으면 되기 때문입니다. 그 밖의 까닭은 여러분의 log에만 `debug`로 남습니다. 이 모두가 계약에
있습니다.

토큰은 만료될 때까지 유효합니다. 발급자가 그 사용자를 막았어도 그렇습니다. 그러니 발급자가 짧은 토큰을 내게 하고, 기다릴 수 없는
일은 여러분의 데이터베이스를 보세요.

## 열쇠

첫 토큰이 올 때 읽고, 토큰이 오는 동안 10분마다 다시 읽습니다. 발급자는 언제든 열쇠를 바꿀 수 있습니다. 모르는 열쇠로 서명한 토큰이
오면 프로세스가 열쇠를 다시 물어봅니다. 다만 누가 무엇을 지어내든 10초에 한 번보다 자주 묻지는 않습니다.

발급자가 답하지 않으면 알고 있는 열쇠를 하루 동안 씁니다. 아는 열쇠가 없으면 토큰이 유효한지 아무도 말할 수 없으므로 503입니다.
401이라면 client가 좋은 토큰을 버리게 됩니다. 이 때문에 `/readyz`가 실패하게 만들지는 마세요. 여러분의 다른 프로세스도 열쇠를 읽지
못하기는 마찬가지입니다.
