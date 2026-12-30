//! It only pretends to be the OpenID provider of an organisation: whoever comes says who they
//! are, and it believes them. For trying out Studio, and for its tests.

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use jsonwebtoken::jwk::Jwk;
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use ranvier_http::http::{HeaderMap, header};
use ranvier_http::{Body, Endpoint, Html, Problem, Query, Routes, State, Status, Untyped};
use reqwest::Url;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::error::Error;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

type AnyError = Box<dyn Error + Send + Sync>;

pub(crate) const CLIENT: &str = "studio";
pub(crate) const SECRET: &str = "only+for trying/it:out";

pub(crate) struct Provider {
    /// Where it is.
    pub(crate) issuer: OnceLock<String>,
    key: EncodingKey,
    /// What everybody may know of the key.
    shown: Value,
    /// Where it sends people back to, and nowhere else.
    studio: String,
    /// What it says of whom, by their names.
    people: BTreeMap<String, Value>,
    /// What was asked for the codes that nobody has used yet, and for whom.
    codes: Mutex<HashMap<String, (Asked, String)>>,
    /// What is different from what it should be: for tests.
    pub(crate) twist: Mutex<Value>,
}

fn with(to: &mut Value, more: &Value) {
    let more = more.as_object().into_iter().flatten();
    for (name, value) in more {
        to[name] = value.clone();
    }
}

impl Provider {
    pub(crate) fn new(studio: &str, people: &[(&str, Value)]) -> Result<Arc<Self>, AnyError> {
        let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)?.serialize_der();
        let key = EncodingKey::from_ec_der(&key);
        let mut shown = Jwk::from_encoding_key(&key, Algorithm::ES256)?;
        shown.common.key_id = Some("1".to_owned());
        let people = people.iter().cloned();
        Ok(Arc::new(Self {
            issuer: OnceLock::new(),
            studio: studio.to_owned(),
            key,
            shown: json!({ "keys": [shown] }),
            people: people.map(|(name, said)| (name.to_owned(), said)).collect(),
            codes: Mutex::default(),
            twist: Mutex::default(),
        }))
    }

    fn twisted(&self, what: &str) -> Value {
        let twist = self.twist.lock().unwrap_or_else(PoisonError::into_inner);
        twist[what].clone()
    }

    fn issuer(&self) -> &str {
        self.issuer.get().map_or("", String::as_str)
    }

    fn about(&self) -> Value {
        let issuer = self.issuer().trim_end_matches('/');
        let mut about = json!({
            "issuer": self.issuer(),
            "authorization_endpoint": format!("{issuer}/authorize"),
            "token_endpoint": format!("{issuer}/token"),
            "jwks_uri": format!("{issuer}/keys"),
        });
        with(&mut about, &self.twisted("about"));
        about
    }

    /// Lets this person in, who came with this question: where the browser goes back to.
    pub(crate) fn admit(&self, asked: HashMap<String, String>, who: &str) -> String {
        let code = Uuid::new_v4().to_string();
        let of = |name: &str| asked.get(name).cloned().unwrap_or_default();
        let back = format!("{}?code={code}&state={}", of("redirect_uri"), of("state"));
        let mut codes = self.codes.lock().unwrap_or_else(PoisonError::into_inner);
        codes.insert(code, (asked, who.to_owned()));
        back
    }

    fn redeem(&self, headers: &HeaderMap, form: &HashMap<String, String>) -> Option<Value> {
        let said = |name: &str| form.get(name).map(String::as_str);
        let basic = headers
            .get(header::AUTHORIZATION)
            .and_then(|it| it.to_str().ok());
        let basic = basic.and_then(|it| STANDARD.decode(it.strip_prefix("Basic ")?).ok());
        // It is encoded, and not only the whole.
        let is_basic = basic.is_some_and(|it| it == b"studio:only%2Bfor%20trying%2Fit%3Aout");
        let is_in_form = said("client_id") == Some(CLIENT) && said("client_secret") == Some(SECRET);
        let wants_form = self.about()["token_endpoint_auth_methods_supported"].is_array();
        if (is_basic, is_in_form) != (!wants_form, wants_form) {
            return None;
        }
        let mut codes = self.codes.lock().unwrap_or_else(PoisonError::into_inner);
        let (asked, who) = codes.remove(said("code")?)?;
        let verified = URL_SAFE_NO_PAD.encode(Sha256::digest(said("code_verifier")?));
        let is_same = asked.get("code_challenge") == Some(&verified)
            && asked.get("redirect_uri").map(String::as_str) == said("redirect_uri")
            && said("grant_type") == Some("authorization_code");
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
        let mut claims = json!({
            "iss": self.issuer(), "aud": CLIENT, "sub": who, "exp": now + 600,
            "nonce": asked.get("nonce"),
        });
        with(&mut claims, self.people.get(&who)?);
        if let (Some(gone), Some(claims)) =
            (self.twisted("without").as_str(), claims.as_object_mut())
        {
            claims.remove(gone);
        }
        with(&mut claims, &self.twisted("claims"));
        let mut header = Header::new(Algorithm::ES256);
        header.kid = Some("1".to_owned());
        let token = jsonwebtoken::encode(&header, &claims, &self.key).ok()?;
        is_same.then(|| json!({"access_token": "x", "token_type": "Bearer", "id_token": token}))
    }
}

type Asked = HashMap<String, String>;

async fn about(State(its): State<Provider>) -> Untyped<Value> {
    Untyped(its.about())
}

async fn keys(State(its): State<Provider>) -> Untyped<Value> {
    Untyped(its.shown.clone())
}

/// The page where people say who they are.
async fn authorize(
    State(its): State<Provider>,
    Query(asked): Query<Asked>,
) -> Result<Html<String>, Problem> {
    if asked.get("redirect_uri") != Some(&its.studio) {
        return Err(Problem::new(400, "this is no address of Studio"));
    }
    let link = |name: &String| {
        let back = its
            .admit(asked.clone(), name)
            .replace('&', "&amp;")
            .replace('"', "&quot;");
        format!("<p><a href=\"{back}\">{name}</a></p>")
    };
    let links: String = its.people.keys().map(link).collect();
    let title = "Who are you?";
    Ok(Html(format!(
        "<!doctype html><title>{title}</title><h1>{title}</h1>{links}"
    )))
}

async fn token(
    State(its): State<Provider>,
    headers: HeaderMap,
    mut body: Body,
) -> Result<Untyped<Value>, Status<400, Untyped<Value>>> {
    let body = body.read(64 << 10).await.unwrap_or_default();
    let form = format!("form:?{}", String::from_utf8_lossy(&body)).parse::<Url>();
    let form = form.map(|url| url.query_pairs().into_owned().collect());
    let token = form.ok().and_then(|form| its.redeem(&headers, &form));
    let refused = || Status(Untyped(json!({"error": "invalid_grant"})));
    token.map(Untyped).ok_or_else(refused)
}

pub(crate) fn routes(provider: Arc<Provider>) -> Endpoint {
    Routes::new()
        .get("/.well-known/openid-configuration", about)
        .get("/keys", keys)
        .get("/authorize", authorize)
        .post("/token", token)
        .with_state(provider)
}
