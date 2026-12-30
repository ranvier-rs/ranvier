---
title: Tokens of another service
description: Let in whoever an issuer has signed in, such as one of OpenID Connect, and know what is checked
---

Another service signs people in, and programs come to your API with a token of it: a JWT in `authorization: Bearer …`. With the
feature `bearer`, `Bearer<Claims>` is an argument that is there only if the token is valid.

The example has a service of its own that only pretends to sign people in, so that there is something to try:

```sh
cargo run -p example-tokens
TOKEN=$(curl -s -X POST localhost:3001/tokens/ann)
curl localhost:3000/me -H "authorization: Bearer $TOKEN"
```

## Whose tokens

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

You need three things from the service that issues them:

- **Its name,** exactly as it is in `iss`: if there is a `/` at its end, it belongs to it.
- **What it calls your API,** in `aud`. That is not the id of a client. A token with the id of a client as its audience tells
  that client who has signed in. Whoever takes it as a key lets one application act for the users of another.
- **Where its keys are.** `https://…/.well-known/openid-configuration` says it as `jwks_uri`. You bring the HTTP client, so your
  proxy and your certificates are its business. Use HTTPS, except on your own machine: whoever can change the keys can sign in as
  anybody.

## Who it is

The token is not your user yet. Say once what you read of it, and how somebody comes from it:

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

If you have to look them up in your database, do it there, by `sub`: a name or an address can go to somebody else one day. What
a token may be used for is another guard:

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

From here on it is as with any other user: [Who asks](/guides/signing-in/) has the rest, also how they become the
`Caller` of a workflow.

## What is checked

- A key of the issuer has signed it. The key says with which algorithm, never the token. Without one of its own, an RSA key is for
  `RS256`. The elliptic ones are for `ES256`, `ES384` or `EdDSA`. A secret that both sides know (`HS256`) is not taken.
- `iss` and `aud` are there, and right.
- `exp` is there and has not passed, and `nbf`, if it is there, has. The clocks may differ by a minute.
- The rest of it fits into your `Claims`.

If something is wrong, the answer is a 401, with what [RFC 6750](https://www.rfc-editor.org/rfc/rfc6750) wants in
`www-authenticate`. The client is told if the token has expired, since it can get a new one. Anything else is only in your log, at
the level `debug`. All of it is in the contract.

A token is good until it expires, even if the issuer has locked its user out. So let the issuer make them short, and look into
your database for what cannot wait.

## The keys

They are read when the first token comes, and again every ten minutes while there are tokens. The issuer can change them whenever
it wants to: a token with a new key makes your process ask for it, but not more often than every ten seconds, whatever somebody
makes up.

If the issuer does not answer, the keys that are known are good for a day. If no key is known, nobody can say whether a
token is valid, and the answer is a 503: with a 401, clients would throw away good tokens. That is not a reason for `/readyz`
to fail: another process of yours cannot read them either.
