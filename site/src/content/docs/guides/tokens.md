---
title: Accepting JWT bearer tokens
description: Accept users signed in by an external issuer, such as an OpenID Connect provider, and know what is verified
---

Another service handles sign-in, and programs call your API with a token from it: a JWT in the header
`authorization: Bearer …`. With the Cargo feature `bearer`, a handler can take `Bearer<Claims>` as an argument, and it is
called only if the token is valid.

The example includes a mock issuer that only pretends to sign users in, so that you have something to try:

```sh
cargo run -p example-tokens
TOKEN=$(curl -s -X POST localhost:3001/tokens/ann)
curl localhost:3000/me -H "authorization: Bearer $TOKEN"
```

## Configuring the issuer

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

You need three things from the issuer:

- **Its identifier,** exactly as it appears in `iss`. A trailing `/` is part of it.
- **The identifier it uses for your API,** found in `aud` (the audience). This is not a client ID. A token whose audience
  is a client ID tells that client who has signed in. If you accept such a token as a credential, one application can
  act for the users of another.
- **The location of its keys.** `https://…/.well-known/openid-configuration` lists it as `jwks_uri`. You provide the HTTP
  client, so configure proxies and certificates on that client. Use HTTPS except on your own machine: anybody who can
  change the keys can sign in as any user.

## Turning claims into a user

A valid token is not your user yet. Define once which claims you read from it, and how they become a user:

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

If you have to look users up in your database, do it in `from_request`, by `sub`: a name or an email address can belong to
somebody else one day. What a token may be used for (its scopes) is checked by another guard:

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

From here on, this user works like any other. [Authentication and authorization](/guides/signing-in/) covers the rest,
including how a user becomes the `Caller` of a workflow.

## What is verified

- **Signature:** a key of the issuer has signed the token. The key decides the algorithm, never the token. If the key
  names none, an RSA key means `RS256`, and an elliptic-curve key means `ES256`, `ES384` or `EdDSA`, depending on its
  curve. A shared secret (`HS256`) is not accepted.
- **Issuer and audience:** `iss` and `aud` are present and match.
- **Time:** `exp` is present and has not passed, and `nbf`, if present, has passed. Clocks may differ by up to a minute.
- **Claims:** the rest of the token deserializes into your `Claims`.

If any check fails, the response is a 401 with a `www-authenticate` header as [RFC 6750](https://www.rfc-editor.org/rfc/rfc6750)
specifies. It tells the client whether the token has expired, since the client can then get a new one. Any other reason
is only in your log, at the level `debug`. The contract of the route lists this 401.

A token stays valid until it expires, even if the issuer has locked its user out. So have the issuer make tokens
short-lived, and check your database for actions that cannot wait that long.

## Keys and key rotation

The keys are fetched when the first token arrives, and again when ten minutes have passed and another token comes. The
issuer can rotate its keys at any time: a token signed with an unknown key makes your process fetch the keys again, but
not more often than every ten seconds, however many forged tokens arrive.

If the issuer does not respond, the keys already known stay valid for a day. If no key is known, nobody can tell whether
a token is valid, so the response is a 503: a 401 would make clients throw away valid tokens. Do not let this fail
`/readyz`: your other processes cannot fetch the keys either.
