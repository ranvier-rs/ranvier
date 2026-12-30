//! People who log in where they log in to everything: at the OpenID provider of their
//! organisation, by the code flow with PKCE.
//!
//! The page of Studio is where the browser comes back to, and sends the code on itself. So the
//! cookie of the session stays one that no other site can make a browser send.

use crate::login::{Answer, Who};
use crate::services::{last, whole};
use crate::settings::{self, People, is_private};
use crate::{IN_BETWEEN, PLAIN_IN_BETWEEN, Studio};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use ranvier_http::http::StatusCode;
use ranvier_http::{ClientIp, Cookie, Cookies, Extension, Json, Problem, State, Tokens};
use reqwest::{Client, Url, redirect};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tokio::time::Instant;
use tower_sessions::Session;
use tower_sessions::cookie::time::OffsetDateTime;
use uuid::Uuid;

/// How long somebody has for the pages of the provider.
const LONGEST: Duration = Duration::from_secs(10 * 60);
/// How long the provider may take for an answer.
const PATIENCE: Duration = Duration::from_secs(5);
/// How long it is known where its pages are.
const FRESH: Duration = Duration::from_secs(10 * 60);
const LARGEST: usize = 1 << 20;
const LONGEST_NAME: usize = 256;

/// RFC 6749 wants the id and the secret encoded, and some providers forget about it: nothing is
/// that does not have to be.
const ENCODED: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

type Claims = Map<String, Value>;

pub(crate) struct Provider {
    settings: settings::Provider,
    secret: Option<String>,
    source: Arc<Source>,
    tokens: Tokens,
}

/// What the provider says about itself.
struct Source {
    issuer: String,
    unencrypted: bool,
    http: Client,
    known: Mutex<Option<(Instant, Arc<About>)>>,
}

#[derive(Deserialize)]
struct About {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    jwks_uri: String,
    token_endpoint_auth_methods_supported: Option<Vec<String>>,
}

impl Source {
    /// An address that it has given, if nobody else can answer there.
    fn address(&self, text: &str) -> Result<Url, String> {
        let url = text.parse::<Url>().ok();
        let is_safe = |url: &Url| is_private(url) || url.scheme() == "http" && self.unencrypted;
        url.filter(is_safe)
            .ok_or_else(|| "it has an address without `https://`".to_owned())
    }

    async fn get(&self, url: &str) -> Result<Vec<u8>, String> {
        let asked = self.http.get(self.address(url)?).send().await;
        let answer = asked.map_err(|error| last(&error))?;
        match answer.status() {
            StatusCode::OK => whole(answer, LARGEST).await,
            status => Err(format!("it answers with {status}")),
        }
    }

    async fn about(&self) -> Result<Arc<About>, String> {
        let mut known = self.known.lock().await;
        if let Some((since, about)) = &*known
            && since.elapsed() < FRESH
        {
            return Ok(about.clone());
        }
        let issuer = self.issuer.trim_end_matches('/');
        let url = format!("{issuer}/.well-known/openid-configuration");
        let about = self
            .get(&url)
            .await
            .map_err(|why| format!("{url}: {why}"))?;
        let about: About = serde_json::from_slice(&about)
            .map_err(|error| format!("{url}: this is no OpenID provider: {error}"))?;
        if about.issuer != self.issuer {
            return Err(format!("{url}: its `issuer` is {:?}", about.issuer));
        }
        let about = Arc::new(about);
        *known = Some((Instant::now(), about.clone()));
        Ok(about)
    }

    async fn keys(&self) -> Result<String, String> {
        let keys = self.get(&self.about().await?.jwks_uri).await?;
        String::from_utf8(keys).map_err(|error| error.to_string())
    }
}

/// What belongs to one login. Only the browser that has begun it knows the first, and all the
/// others are made of it, so that Studio has nothing to remember. It says when that was, and is
/// something else with another time.
pub(crate) struct Way(pub(crate) String);

impl Way {
    fn new() -> Self {
        Self::begun(OffsetDateTime::now_utc().unix_timestamp())
    }

    pub(crate) fn begun(at: i64) -> Self {
        let random = || Uuid::new_v4().simple();
        Self(format!("{at}.{}{}", random(), random()))
    }

    fn is_over(&self) -> bool {
        let begun = self
            .0
            .split_once('.')
            .and_then(|(at, _)| at.parse::<i64>().ok());
        let now = OffsetDateTime::now_utc().unix_timestamp();
        begun.is_none_or(|begun| now.saturating_sub(begun) >= LONGEST.as_secs().cast_signed())
    }

    fn made(&self, what: &str) -> String {
        URL_SAFE_NO_PAD.encode(Sha256::digest(format!("{what}{}", self.0)))
    }

    fn challenge(&self) -> String {
        self.made("")
    }

    pub(crate) fn state(&self) -> String {
        self.made("state ")
    }

    fn nonce(&self) -> String {
        self.made("nonce ")
    }
}

fn away() -> Problem {
    Problem::new(404, "nobody logs in to this Studio elsewhere")
}

fn silent(why: &str) -> Problem {
    tracing::error!(why, "the provider cannot be used");
    let detail = "where you log in there is no answer that Studio can use; its log says why";
    Problem::new(502, detail)
}

impl Provider {
    /// Reads the secret.
    pub(crate) fn new(settings: settings::Provider) -> Result<Self, String> {
        let of = |error: String| format!("the provider: {error}");
        let secret = settings.secret().map_err(of)?;
        let mut http = Client::builder()
            .user_agent(concat!("ranvier-studio/", env!("CARGO_PKG_VERSION")))
            // The code and the secret are for this server and no other one.
            .redirect(redirect::Policy::none())
            .timeout(PATIENCE);
        if settings.issuer.starts_with("http:") {
            http = http.no_proxy();
        }
        let source = Arc::new(Source {
            issuer: settings.issuer.clone(),
            unencrypted: settings.unencrypted,
            http: http.build().map_err(|error| of(error.to_string()))?,
            known: Mutex::default(),
        });
        let its = source.clone();
        let tokens = Tokens::new(&*settings.issuer, &*settings.client_id, move || {
            let its = its.clone();
            async move { Ok(its.keys().await?) }
        });
        Ok(Self {
            settings,
            secret,
            source,
            tokens,
        })
    }

    /// Whether it is there and is what the file says.
    pub(crate) async fn greet(&self) -> Result<(), String> {
        self.source.about().await.map(|_| ())
    }

    fn cookie_name(&self) -> &'static str {
        match self.settings.studio_url.scheme() {
            "https" => IN_BETWEEN,
            _ => PLAIN_IN_BETWEEN,
        }
    }

    fn cookie(&self, way: Option<Way>) -> Cookie {
        let name = self.cookie_name();
        let cookie = way.map_or_else(
            || Cookie::gone(name),
            |way| Cookie::new(name, way.0).max_age(LONGEST),
        );
        match name {
            PLAIN_IN_BETWEEN => cookie.strict().without_https(),
            _ => cookie.strict(),
        }
    }

    /// The page of the provider for this login.
    async fn page(&self, way: &Way) -> Result<Url, String> {
        let about = self.source.about().await?;
        let mut url = self.source.address(&about.authorization_endpoint)?;
        let its = &self.settings;
        let scopes = ["openid", "profile", "email"].into_iter();
        let scopes: Vec<_> = scopes
            .chain(its.scopes.iter().map(String::as_str))
            .collect();
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &its.client_id)
            .append_pair("redirect_uri", its.studio_url.as_str())
            .append_pair("scope", &scopes.join(" "))
            .append_pair("state", &way.state())
            .append_pair("nonce", &way.nonce())
            .append_pair("code_challenge", &way.challenge())
            .append_pair("code_challenge_method", "S256");
        Ok(url)
    }

    /// What it says of whom it has given this code for.
    async fn redeem(&self, way: &Way, code: &str) -> Result<Claims, String> {
        #[derive(Deserialize)]
        struct Given {
            id_token: Option<String>,
            error: Option<String>,
        }
        let about = self.source.about().await?;
        let its = &self.settings;
        let mut form = vec![
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", its.studio_url.as_str()),
            ("code_verifier", &way.0),
        ];
        let mut asked = self
            .source
            .http
            .post(self.source.address(&about.token_endpoint)?);
        let methods = about.token_endpoint_auth_methods_supported.as_deref();
        // The first is what there is if it says nothing.
        let has = |name: &str| methods.is_some_and(|all| all.iter().any(|it| it == name));
        let is_in_form = has("client_secret_post") && !has("client_secret_basic");
        match &self.secret {
            Some(secret) if !is_in_form => {
                let encoded = |text: &str| utf8_percent_encode(text, ENCODED).to_string();
                asked = asked.basic_auth(encoded(&its.client_id), Some(encoded(secret)));
            }
            secret => {
                form.push(("client_id", &its.client_id));
                form.extend(secret.iter().map(|secret| ("client_secret", &**secret)));
            }
        }
        let answer = asked.form(&form).send().await;
        let answer = answer.map_err(|error| last(&error))?;
        let status = answer.status();
        let given = whole(answer, LARGEST).await?;
        let given = serde_json::from_slice::<Given>(&given).ok();
        let token = match given {
            Some(Given {
                id_token: Some(token),
                ..
            }) if status == StatusCode::OK => token,
            Some(Given {
                error: Some(error), ..
            }) => {
                return Err(format!("for the code it says {error:?}"));
            }
            _ => {
                return Err(format!(
                    "for the code it answers with {status} and no id token"
                ));
            }
        };
        let claims: Claims = self.tokens.read(&token).await.map_err(|error| {
            format!(
                "its id token is {error:?}: it has to be for this client, not over yet, and \
                 signed with a public key of the provider such as RS256 or ES256"
            )
        })?;
        let is_ours = claims.get("azp").is_none_or(|azp| *azp == *its.client_id);
        if claims.get("nonce") != Some(&way.nonce().into()) || !is_ours {
            return Err("its id token is for another login".to_owned());
        }
        Ok(claims)
    }

    /// Who that is in the file. If it is nobody, why.
    fn who(&self, claims: &Claims) -> Result<Who, String> {
        let its = &self.settings;
        let name = claims.get(&its.name_claim).and_then(Value::as_str);
        let is_name = |name: &&str| !name.is_empty() && name.len() <= LONGEST_NAME;
        let Some(name) = name.filter(is_name) else {
            return Err(format!(
                "there is no name in the claim {:?}",
                its.name_claim
            ));
        };
        if name.starts_with("ranvier:") {
            return Err("a name that starts with `ranvier:` belongs to the library".to_owned());
        }
        let is_doubtful =
            its.name_claim == "email" || its.people.iter().any(|people| people.claim == "email");
        // Some say it as a text, and some do not say it. Then the file has to know whether anybody
        // can write what they like there.
        let is_verified = match claims.get("email_verified") {
            Some(said) => *said == true || *said == "true",
            None => its.trust_email,
        };
        if is_doubtful && !is_verified {
            return Err(
                "the provider does not say that it has verified the email address \
                        (`email_verified`)"
                    .to_owned(),
            );
        }
        let fits = |people: &&People| match claims.get(&people.claim) {
            Some(Value::String(it)) => *it == people.value,
            Some(Value::Array(all)) => all.iter().any(|it| *it == *people.value),
            _ => false,
        };
        let Some(people) = its.people.iter().find(fits) else {
            let known: Vec<_> = claims.keys().map(String::as_str).collect();
            let known = known.join(", ");
            return Err(format!("none of `people` fits. The claims are {known}"));
        };
        Ok(Who {
            name: name.to_owned(),
            roles: people.roles.clone(),
            tenant: people.tenant.clone(),
        })
    }
}

/// How people log in here.
#[derive(Serialize, JsonSchema)]
pub(crate) struct Ways {
    /// With a name and a password.
    passwords: bool,
    /// Where they log in to everything else.
    provider: Option<There>,
}

#[derive(Serialize, JsonSchema)]
#[schemars(rename = "Provider")]
pub(crate) struct There {
    /// As people call it.
    title: String,
    /// It sends people back to this address of Studio, so they have to begin there.
    studio_url: String,
}

pub(crate) async fn ways(State(studio): State<Studio>) -> Json<Ways> {
    let provider = studio.provider.as_ref();
    Json(Ways {
        passwords: !studio.login.is_empty(),
        provider: provider.map(|it| There {
            title: it.settings.title.clone(),
            studio_url: it.settings.studio_url.to_string(),
        }),
    })
}

/// Where the browser goes now.
#[derive(Serialize, JsonSchema)]
pub(crate) struct Elsewhere {
    url: String,
}

pub(crate) async fn begin(State(studio): State<Studio>) -> Answer<(Cookie, Json<Elsewhere>)> {
    let provider = studio.provider.as_ref().ok_or_else(away)?;
    let way = Way::new();
    let page = provider.page(&way).await.map_err(|why| silent(&why))?;
    let url = page.into();
    Ok((provider.cookie(Some(way)), Json(Elsewhere { url })))
}

/// What the browser has come back with.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Back {
    code: String,
    state: String,
}

pub(crate) async fn finish(
    State(studio): State<Studio>,
    ClientIp(ip): ClientIp,
    Extension(session): Extension<Session>,
    cookies: Cookies,
    Json(Back { code, state }): Json<Back>,
) -> Answer<(Cookie, Json<Who>)> {
    let provider = studio.provider.as_ref().ok_or_else(away)?;
    let way = cookies.get(provider.cookie_name());
    let way = way.map(|text| Way(text.to_owned()));
    let Some(way) = way.filter(|way| way.state() == state && !way.is_over()) else {
        let why = "this login was not begun in this browser, or too long ago: begin again";
        return Err(Problem::new(400, why));
    };
    let claims = provider.redeem(&way, &code).await;
    let claims = claims.map_err(|why| silent(&why))?;
    let who = provider
        .who(&claims)
        .and_then(|who| match studio.login.of(&who.name) {
            Some(_) => Err("an operator with a password has the same name".to_owned()),
            None => Ok(who),
        });
    let who = who.map_err(|why| {
        let subject = claims.get("sub").and_then(Value::as_str);
        tracing::warn!(%ip, subject, why, "somebody whom the file does not let in");
        Problem::new(403, "Studio does not let you in; its log says why")
    })?;
    who.enter(&session).await?;
    tracing::info!(%ip, name = who.name, "logged in with the provider");
    Ok((provider.cookie(None), Json(who)))
}
