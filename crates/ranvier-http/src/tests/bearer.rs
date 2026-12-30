//! The tokens of an issuer.

use super::*;
use jsonwebtoken::jwk::Jwk;
use jsonwebtoken::{Algorithm, EncodingKey, encode};
use serde_json::{Value, json};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::SystemTime;
use tokio::time::advance;

const ISSUER: &str = "https://id.example.com";
const HERE: &str = "https://api.example.com";
const SECOND: Duration = Duration::from_secs(1);

/// One of the issuer.
struct Signs {
    id: &'static str,
    alg: Algorithm,
    key: EncodingKey,
}

impl Signs {
    fn new(id: &'static str, alg: Algorithm) -> Self {
        let kind = match alg {
            Algorithm::ES256 => &rcgen::PKCS_ECDSA_P256_SHA256,
            Algorithm::ES384 => &rcgen::PKCS_ECDSA_P384_SHA384,
            Algorithm::EdDSA => &rcgen::PKCS_ED25519,
            _ => &rcgen::PKCS_RSA_SHA256,
        };
        let mut der = rcgen::KeyPair::generate_for(kind).unwrap().serialize_der();
        let key = match alg {
            Algorithm::ES256 | Algorithm::ES384 => EncodingKey::from_ec_der(&der),
            Algorithm::EdDSA => {
                // The first version of the form, which has no public key after the private one.
                der.truncate(48);
                (der[1], der[4]) = (46, 0);
                EncodingKey::from_ed_der(&der)
            }
            // Without what says that it is an RSA key.
            _ => EncodingKey::from_rsa_der(&der[26..]),
        };
        Self { id, alg, key }
    }

    /// What the issuer shows of it, with this changed.
    fn shown(&self, change: Value) -> Value {
        let key = Jwk::from_encoding_key(&self.key, self.alg).unwrap();
        let mut key = serde_json::to_value(key).unwrap();
        key["kid"] = json!(self.id);
        with(key, change)
    }

    fn sign(&self, claims: &Value) -> String {
        self.sign_as(self.alg, Some(self.id), claims)
    }

    fn sign_as(&self, alg: Algorithm, id: Option<&str>, claims: &Value) -> String {
        let mut header = jsonwebtoken::Header::new(alg);
        header.kid = id.map(str::to_owned);
        encode(&header, claims, &self.key).unwrap()
    }
}

/// `null` takes something away.
fn with(mut value: Value, change: Value) -> Value {
    for (name, new) in change.as_object().unwrap() {
        if new.is_null() {
            value.as_object_mut().unwrap().remove(name);
        } else {
            value[name] = new.clone();
        }
    }
    value
}

/// In so many seconds.
fn at(seconds: i64) -> i64 {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    i64::try_from(now.unwrap().as_secs()).unwrap() + seconds
}

fn claims(change: Value) -> Value {
    let usual = json!({ "sub": "ann", "iss": ISSUER, "aud": HERE, "exp": at(600) });
    with(usual, change)
}

/// What the issuer answers, and how often it was asked. Nothing if it does not work.
#[derive(Default)]
struct Shown {
    keys: Mutex<Option<String>>,
    asked: AtomicUsize,
}

impl Shown {
    fn new(keys: &[Value]) -> Arc<Self> {
        let shown = Arc::<Self>::default();
        shown.show(keys);
        shown
    }

    fn show(&self, keys: &[Value]) {
        *self.keys.lock().unwrap() = Some(json!({ "keys": keys }).to_string());
    }

    fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }

    fn tokens(self: &Arc<Self>) -> Tokens {
        let shown = self.clone();
        Tokens::new(ISSUER, HERE, move || {
            let shown = shown.clone();
            async move {
                shown.asked.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(SECOND / 10).await;
                let keys = shown.keys.lock().unwrap().clone();
                keys.ok_or_else(|| "nobody is there".into())
            }
        })
    }
}

#[derive(Clone, Debug, Deserialize)]
struct Who {
    sub: String,
}

async fn read(tokens: &Tokens, token: &str) -> Result<String, TokenError> {
    tokens.read::<Who>(token).await.map(|who| who.sub)
}

#[tokio::test]
async fn htt_048_a_token_that_is_valid() {
    let kinds = [
        ("ec", Algorithm::ES256),
        ("ec-384", Algorithm::ES384),
        ("ed", Algorithm::EdDSA),
        ("rsa", Algorithm::RS256),
        ("rsa-pss", Algorithm::PS384),
    ];
    let all: Vec<_> = kinds.map(|(id, alg)| Signs::new(id, alg)).into();
    let mut shown: Vec<_> = all.iter().map(|it| it.shown(json!({}))).collect();
    // What nobody here knows does no harm to the others.
    shown.extend([json!({ "kty": "new" }), json!(1), json!({ "kty": "RSA" })]);
    let tokens = Shown::new(&shown).tokens();
    for key in &all {
        let token = key.sign(&claims(json!({})));
        assert_eq!(read(&tokens, &token).await, Ok("ann".into()), "{}", key.id);
    }
    let ec = &all[0];
    for fine in [
        json!({ "aud": ["another", HERE] }),
        json!({ "exp": at(-30) }),
        json!({ "nbf": at(30) }),
        json!({ "nbf": at(-600) }),
    ] {
        let token = ec.sign(&claims(fine.clone()));
        assert_eq!(read(&tokens, &token).await, Ok("ann".into()), "{fine}");
    }

    // Without an algorithm of its own a key has the usual one, and without an id it is the only one.
    for key in &all[..4] {
        let shown = key.shown(json!({ "alg": null, "use": "sig", "key_ops": ["verify"] }));
        let tokens = Shown::new(&[shown]).tokens();
        let token = key.sign_as(key.alg, None, &claims(json!({})));
        assert_eq!(read(&tokens, &token).await, Ok("ann".into()), "{}", key.id);
    }
}

#[tokio::test]
async fn htt_048_a_token_that_is_not() {
    let (ec, other) = (
        Signs::new("ec", Algorithm::ES256),
        Signs::new("ec", Algorithm::ES256),
    );
    let rsa = Signs::new("rsa", Algorithm::RS256);
    let second = Signs::new("second", Algorithm::RS256);
    let shown = [&ec, &rsa, &second].map(|it| it.shown(json!({})));
    let tokens = Shown::new(&shown).tokens();
    let refuses = async |token: String, why: &str| {
        assert_eq!(
            read(&tokens, &token).await,
            Err(TokenError::Invalid),
            "{why}"
        );
    };
    for wrong in [
        json!({ "iss": "https://id.example.com/" }),
        json!({ "iss": null }),
        json!({ "iss": 1 }),
        json!({ "aud": "https://other.example.com" }),
        json!({ "aud": ["one", "two"] }),
        json!({ "aud": [] }),
        json!({ "aud": null }),
        json!({ "exp": null }),
        json!({ "exp": "never" }),
        json!({ "nbf": at(120) }),
        json!({ "nbf": "now" }),
        json!({ "sub": null }),
    ] {
        refuses(ec.sign(&claims(wrong.clone())), &wrong.to_string()).await;
    }
    let old = ec.sign(&claims(json!({ "exp": at(-120) })));
    assert_eq!(read(&tokens, &old).await, Err(TokenError::Expired));
    // Only whoever could sign it is told that it is old.
    let old = other.sign(&claims(json!({ "exp": at(-120) })));
    refuses(old, "the time of a token that somebody else has signed").await;

    let good = claims(json!({}));
    refuses(other.sign(&good), "another key with the same id").await;
    refuses(
        rsa.sign_as(Algorithm::RS512, Some("rsa"), &good),
        "an algorithm that is not the one of the key",
    )
    .await;
    refuses(
        rsa.sign_as(Algorithm::RS256, None, &good),
        "without an id, and there are two it could be",
    )
    .await;
    let unknown = ec.sign_as(Algorithm::ES256, Some("mine"), &good);
    refuses(unknown, "an unknown key").await;

    // What everybody can read of the key is no secret to sign with.
    let public = shown[1]["n"].as_str().unwrap();
    let mut header = jsonwebtoken::Header::new(Algorithm::HS256);
    header.kid = Some("rsa".to_owned());
    let secret = EncodingKey::from_secret(public.as_bytes()).unwrap();
    refuses(encode(&header, &good, &secret).unwrap(), "HS256").await;
    // A key that comes with the token is not looked at.
    let mut header = jsonwebtoken::Header::new(Algorithm::ES256);
    header.jwk = Some(Jwk::from_encoding_key(&other.key, other.alg).unwrap());
    refuses(encode(&header, &good, &other.key).unwrap(), "its own key").await;

    let token = ec.sign(&good);
    let (signed, signature) = token.rsplit_once('.').unwrap();
    let (_, said) = signed.split_once('.').unwrap();
    // {"alg":"none"}, {"alg":"ES256","kid":"ec","crit":["x"],"x":1}
    let none = "eyJhbGciOiJub25lIn0";
    let critical = "eyJhbGciOiJFUzI1NiIsImtpZCI6ImVjIiwiY3JpdCI6WyJ4Il0sIngiOjF9";
    for made_up in [
        format!("{none}.{said}."),
        format!("{none}.{said}.{signature}"),
        format!("{critical}.{said}.{signature}"),
        format!("{signed}."),
        format!("{token}.{signature}"),
        format!("{token}A"),
        signed.to_owned(),
        "..".to_owned(),
        "\u{e4}.\u{e4}.\u{e4}".to_owned(),
        String::new(),
    ] {
        refuses(made_up.clone(), &made_up).await;
    }
    assert_eq!(read(&tokens, &token).await, Ok("ann".into()));
}

#[tokio::test]
async fn htt_048_keys_that_are_not_for_this() {
    let rsa = Signs::new("rsa", Algorithm::RS256);
    let ec = Signs::new("ec", Algorithm::ES256);
    let secret = json!({ "kty": "oct", "kid": "own", "alg": "HS256", "k": "c2VjcmV0" });
    let mut header = jsonwebtoken::Header::new(Algorithm::HS256);
    header.kid = Some("own".to_owned());
    let own = encode(
        &header,
        &claims(json!({})),
        &EncodingKey::from_secret(b"secret").unwrap(),
    );
    let signed = |key: &Signs| key.sign(&claims(json!({})));
    for (shown, token) in [
        (secret, own.unwrap()),
        (rsa.shown(json!({ "use": "enc" })), signed(&rsa)),
        (rsa.shown(json!({ "key_ops": ["encrypt"] })), signed(&rsa)),
        (rsa.shown(json!({ "alg": "RSA-OAEP" })), signed(&rsa)),
        (rsa.shown(json!({ "alg": "ES256" })), signed(&rsa)),
        (ec.shown(json!({ "alg": "ES384" })), signed(&ec)),
        (ec.shown(json!({ "crv": "P-521" })), signed(&ec)),
    ] {
        // Nothing else is there: the issuer has shown no key at all.
        let tokens = Shown::new(std::slice::from_ref(&shown)).tokens();
        assert_eq!(
            read(&tokens, &token).await,
            Err(TokenError::Unknown),
            "{shown}"
        );
        let other = Signs::new("other", Algorithm::ES256);
        let tokens = Shown::new(&[shown.clone(), other.shown(json!({}))]).tokens();
        assert_eq!(
            read(&tokens, &token).await,
            Err(TokenError::Invalid),
            "{shown}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn htt_049_keys_change() {
    let (old, new) = (
        Signs::new("old", Algorithm::ES256),
        Signs::new("new", Algorithm::ES256),
    );
    let shown = Shown::new(&[old.shown(json!({}))]);
    let tokens = shown.tokens();
    let with_old = old.sign(&claims(json!({})));
    let with_new = new.sign(&claims(json!({})));
    assert_eq!(shown.asked(), 0);
    // Whoever comes first asks for all.
    let together = tokio::join!(
        read(&tokens, &with_old),
        read(&tokens, &with_old),
        read(&tokens, &with_old)
    );
    assert_eq!(
        together,
        (Ok("ann".into()), Ok("ann".into()), Ok("ann".into()))
    );
    assert_eq!(shown.asked(), 1);

    // Tokens that are made up do not make it ask all the time.
    shown.show(&[new.shown(json!({}))]);
    for _ in 0..5 {
        assert_eq!(read(&tokens, &with_new).await, Err(TokenError::Invalid));
    }
    assert_eq!(shown.asked(), 1);
    advance(10 * SECOND).await;
    assert_eq!(read(&tokens, &with_new).await, Ok("ann".into()));
    assert_eq!(shown.asked(), 2);
    // One that the issuer has taken back is not good any more.
    assert_eq!(read(&tokens, &with_old).await, Err(TokenError::Invalid));

    // That is found out also if nobody comes with a new one, and nobody waits for it.
    shown.show(&[old.shown(json!({}))]);
    advance(10 * MINUTE - SECOND).await;
    assert_eq!(read(&tokens, &with_new).await, Ok("ann".into()));
    tokio::time::sleep(SECOND).await;
    assert_eq!(shown.asked(), 2);
    for _ in 0..3 {
        assert_eq!(read(&tokens, &with_new).await, Ok("ann".into()));
    }
    tokio::time::sleep(SECOND).await;
    assert_eq!(shown.asked(), 3);
    assert_eq!(read(&tokens, &with_new).await, Err(TokenError::Invalid));
    assert_eq!(read(&tokens, &with_old).await, Ok("ann".into()));
}

#[tokio::test(start_paused = true)]
async fn htt_049_an_issuer_that_does_not_answer() {
    let key = Signs::new("key", Algorithm::ES256);
    let token = key.sign(&claims(json!({ "exp": at(1_000_000) })));
    let stranger = Signs::new("stranger", Algorithm::ES256).sign(&claims(json!({})));
    let shown = Arc::<Shown>::default();
    let tokens = shown.tokens();
    for _ in 0..5 {
        assert_eq!(read(&tokens, &token).await, Err(TokenError::Unknown));
    }
    assert_eq!(shown.asked(), 1);
    // It is soon asked again as long as nobody can be let in.
    shown.show(&[key.shown(json!({}))]);
    advance(SECOND).await;
    assert_eq!(read(&tokens, &token).await, Ok("ann".into()));
    assert_eq!(read(&tokens, &stranger).await, Err(TokenError::Invalid));

    // What is known is good for a day. Whether something else is a key, nobody can say.
    *shown.keys.lock().unwrap() = Some("<html>".to_owned());
    advance(MINUTE).await;
    assert_eq!(read(&tokens, &stranger).await, Err(TokenError::Unknown));
    assert_eq!(read(&tokens, &stranger).await, Err(TokenError::Unknown));
    assert_eq!(shown.asked(), 3);
    advance(23 * 60 * MINUTE).await;
    assert_eq!(read(&tokens, &token).await, Ok("ann".into()));
    advance(60 * MINUTE).await;
    assert_eq!(read(&tokens, &token).await, Err(TokenError::Unknown));

    // One that hangs is given up.
    let silent = Tokens::new(ISSUER, HERE, async || std::future::pending().await);
    let asked = tokio::time::Instant::now();
    assert_eq!(read(&silent, &token).await, Err(TokenError::Unknown));
    assert_eq!(asked.elapsed().as_secs(), 10);
}

struct App(Tokens);

impl AsRef<Tokens> for App {
    fn as_ref(&self) -> &Tokens {
        &self.0
    }
}

#[tokio::test]
async fn htt_048_in_a_request() {
    async fn name(Bearer(who): Bearer<Who>) -> Json<String> {
        Json(who.sub)
    }
    // The policy has looked at it, and the handler gets the same.
    let who = || Who {
        sub: "ann".to_owned(),
    };
    let kept = <Bearer<Who> as FromRequest<App>>::keep(&Bearer(who()));
    assert_eq!(kept.map(|Bearer(who)| who.sub), Some(who().sub));
    let routes = || Routes::new().get("/", name).require::<Bearer<Who>>();
    let contract = routes().contracts().remove(0);
    let answer = |status: u16| {
        let mut answers = contract.answers.iter();
        answers
            .find(|it| it.status.is_some_and(|it| it == status))
            .unwrap()
    };
    assert_eq!(contract.security, [vec![SecurityScheme::bearer()]]);
    assert_eq!(answer(401).headers[0].name, "www-authenticate");
    assert_eq!(answer(401).description, "nobody has said who asks");
    assert_eq!(answer(503).contents.len(), 1);

    let key = Signs::new("key", Algorithm::ES256);
    let shown = Shown::new(&[key.shown(json!({}))]);
    let endpoint = routes().with_state(Arc::new(App(shown.tokens())));
    let token = key.sign(&claims(json!({})));
    let old = key.sign(&claims(json!({ "exp": at(-120) })));
    let good = format!("Bearer {token}");
    let ask = async |endpoint: &Endpoint, headers: &[&str]| {
        let mut request = http::Request::get("/");
        for header in headers {
            request = request.header("authorization", *header);
        }
        let mut answer = endpoint.ask(request.body(Body::empty()).unwrap()).await;
        let how = answer.headers().get("www-authenticate").cloned();
        let read = answer.body_mut().read(1000).await.unwrap();
        // The token is nowhere in it.
        assert!(!String::from_utf8_lossy(&read).contains(&token));
        let how = how.map(|how| how.to_str().unwrap().to_owned());
        (answer.status().as_u16(), how.unwrap_or_default())
    };
    let none = || (200, String::new());
    assert_eq!(ask(&endpoint, &[&good]).await, none());
    assert_eq!(ask(&endpoint, &[&format!("bearer  {token}")]).await, none());
    for nobody in [
        &[][..],
        &["Basic YTpi"],
        &[&token],
        &["Bearer"],
        &[&good, &good],
    ] {
        let expected = (401, "Bearer".to_owned());
        assert_eq!(ask(&endpoint, nobody).await, expected, "{nobody:?}");
    }
    let invalid = r#"Bearer error="invalid_token""#;
    assert_eq!(
        ask(&endpoint, &["Bearer x"]).await,
        (401, invalid.to_owned())
    );
    let expired = format!("{invalid}, error_description=\"the token has expired\"");
    assert_eq!(
        ask(&endpoint, &[&format!("Bearer {old}")]).await,
        (401, expired)
    );
    let silent = Arc::<Shown>::default().tokens();
    let endpoint = routes().with_state(Arc::new(App(silent)));
    assert_eq!(ask(&endpoint, &[&good]).await, (503, String::new()));
}
