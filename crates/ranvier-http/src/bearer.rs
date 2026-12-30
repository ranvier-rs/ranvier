use crate::contract::{Answer, Contract, Header};
use crate::{CheckError, FromRequest, Problem, Reply, Request, Response, SecurityScheme};
use http::HeaderValue;
use http::header::{AUTHORIZATION, WWW_AUTHENTICATE};
use jsonwebtoken::crypto::{CryptoProvider, aws_lc};
use jsonwebtoken::errors::ErrorKind;
use jsonwebtoken::jwk::{AlgorithmParameters, EllipticCurve, Jwk, KeyOperations, PublicKeyUse};
use jsonwebtoken::{Algorithm, AlgorithmFamily, DecodingKey, Validation};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::error::Error;
use std::fmt;
use std::pin::Pin;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;
use tokio::time::Instant;

/// After this the keys are read again, while the known ones are still taken.
const FRESH: Duration = Duration::from_secs(10 * 60);
/// So long they are taken if the issuer does not answer any more.
const LAST: Duration = Duration::from_secs(24 * 60 * 60);
/// The issuer is not asked more often than this, whatever tokens somebody makes up.
const PAUSE: Duration = Duration::from_secs(10);
/// The same as long as no key is known, and nobody can be let in.
const SHORT_PAUSE: Duration = Duration::from_secs(1);
/// How long the issuer may take.
const LONGEST: Duration = Duration::from_secs(10);

/// What the token of a request says, if it is valid: an issuer has signed that `C`.
///
/// Take it in the [`FromRequest`] of your own user. The state says by
/// [`AsRef`] which [`Tokens`] it takes.
///
/// ```
/// use ranvier_http::{Bearer, Contract, FromRequest, Request, Response, Tokens};
/// use serde::Deserialize;
/// use std::sync::Arc;
///
/// struct App {
///     tokens: Tokens,
/// }
///
/// impl AsRef<Tokens> for App {
///     fn as_ref(&self) -> &Tokens {
///         &self.tokens
///     }
/// }
///
/// #[derive(Clone, Deserialize)]
/// struct Claims {
///     sub: String,
/// }
///
/// struct User {
///     id: String,
/// }
///
/// impl FromRequest<App> for User {
///     fn describe(contract: &mut Contract) {
///         <Bearer<Claims> as FromRequest<App>>::describe(contract);
///     }
///
///     async fn from_request(request: &mut Request, app: &Arc<App>) -> Result<Self, Response> {
///         let Bearer(claims) = Bearer::<Claims>::take(request, app).await?;
///         Ok(Self { id: claims.sub })
///     }
/// }
/// ```
#[derive(Clone, Debug)]
pub struct Bearer<C>(pub C);

/// The tokens of one issuer that are meant for this application: JWTs, such as the access tokens
/// of OpenID Connect.
///
/// One is valid if a key of the issuer has signed it, `iss` is the issuer, `aud` is or has the
/// audience, and it is between `nbf`, if it says one, and `exp`, give or take a minute. All of
/// them but `nbf` have to be there. What algorithm it is signed with is up to the key, never to
/// the token, and a key that also the issuer has to keep secret is none.
///
/// The keys are read when the first token comes, every ten minutes while there are tokens, and
/// when one is signed with a key that is not known yet, but not more often than every ten
/// seconds. If the issuer does not answer, the known ones are good for a day.
///
/// ```
/// use ranvier_http::Tokens;
/// # async fn get(_: &str) -> std::io::Result<String> { Ok(String::new()) }
///
/// let tokens = Tokens::new("https://id.example.com", "https://api.example.com", async || {
///     // With the HTTP client of your choice. Its address is the `jwks_uri` in
///     // https://id.example.com/.well-known/openid-configuration
///     Ok(get("https://id.example.com/keys").await?)
/// });
/// ```
#[derive(Clone)]
pub struct Tokens(Arc<Issuer>);

/// Why there is nobody a request can be from. As a [`Reply`] it says so as RFC 6750 wants it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TokenError {
    /// There is no token.
    Missing,
    /// It was valid. The client needs a new one.
    Expired,
    /// It is not one of this issuer for this application. The log says why, at the level `debug`.
    Invalid,
    /// The keys of the issuer cannot be read, so nobody knows. The log says why.
    Unknown,
}

type Reading = Pin<Box<dyn Future<Output = Result<String, CheckError>> + Send>>;

struct Issuer {
    name: String,
    audience: String,
    read: Box<dyn Fn() -> Reading + Send + Sync>,
    known: RwLock<Arc<Known>>,
    /// Only one asks at a time.
    asking: Mutex<()>,
}

#[derive(Default)]
struct Known {
    keys: Vec<Key>,
    /// When they were read.
    since: Option<Instant>,
    /// When that was tried for the last time.
    tried: Option<Instant>,
}

#[derive(Clone)]
struct Key {
    id: Option<String>,
    algorithm: Algorithm,
    key: DecodingKey,
}

impl Tokens {
    /// Those with this `iss` and this `aud`, exactly as they are written in the tokens. `keys`
    /// gets the JSON Web Key Set of the issuer: over HTTPS, since whoever can change it can sign
    /// in as anybody.
    ///
    /// The audience is what the issuer calls this application as an API. The id of a client is
    /// in tokens that tell this client who has signed in. Those are for you only if you are the
    /// client that has just got one from the issuer.
    pub fn new<R>(
        issuer: impl Into<String>,
        audience: impl Into<String>,
        keys: impl Fn() -> R + Send + Sync + 'static,
    ) -> Self
    where
        R: Future<Output = Result<String, CheckError>> + Send + 'static,
    {
        // There is none by itself if something else in the application has chosen another one.
        if CryptoProvider::try_get_default().is_none() {
            _ = aws_lc::DEFAULT_PROVIDER.install_default();
        }
        Self(Arc::new(Issuer {
            name: issuer.into(),
            audience: audience.into(),
            read: Box::new(move || Box::pin(keys())),
            known: RwLock::default(),
            asking: Mutex::default(),
        }))
    }

    /// What this token says, if it is valid. For one that does not come in the header.
    pub async fn read<C: DeserializeOwned>(&self, token: &str) -> Result<C, TokenError> {
        let header = jsonwebtoken::decode_header(token).map_err(|error| self.not_valid(&error))?;
        let key = self.0.key(header.kid.as_deref(), header.alg).await?;
        let mut rules = Validation::new(key.algorithm);
        rules.set_required_spec_claims(&["exp", "iss", "aud"]);
        rules.set_issuer(&[&self.0.name]);
        rules.set_audience(&[&self.0.audience]);
        rules.validate_nbf = true;
        let read = jsonwebtoken::decode(token, &key.key, &rules);
        Ok(read.map_err(|error| self.not_valid(&error))?.claims)
    }

    fn not_valid(&self, error: &jsonwebtoken::errors::Error) -> TokenError {
        if matches!(error.kind(), ErrorKind::ExpiredSignature) {
            return TokenError::Expired;
        }
        tracing::debug!(issuer = self.0.name, %error, "a token is not valid");
        TokenError::Invalid
    }
}

impl Issuer {
    fn known(&self) -> Arc<Known> {
        let known = self.known.read().unwrap_or_else(PoisonError::into_inner);
        known.clone()
    }

    async fn key(self: &Arc<Self>, id: Option<&str>, alg: Algorithm) -> Result<Key, TokenError> {
        let known = self.known();
        if let Some(key) = known.find(id, alg) {
            // Nobody waits for this, and one is enough.
            if known.is_older(FRESH) && known.may_ask() && self.asking.try_lock().is_ok() {
                self.ask();
            }
            return Ok(key);
        }
        // On its own: if this request ends, the next one has the keys.
        _ = self.ask().await;
        let known = self.known();
        known.find(id, alg).ok_or_else(|| {
            if known.since.is_none() || known.since != known.tried {
                return TokenError::Unknown;
            }
            tracing::debug!(issuer = self.name, id, ?alg, "a token has an unknown key");
            TokenError::Invalid
        })
    }

    fn ask(self: &Arc<Self>) -> JoinHandle<()> {
        let issuer = self.clone();
        tokio::spawn(async move {
            let _only_one = issuer.asking.lock().await;
            let known = issuer.known();
            // Somebody else may have asked meanwhile.
            if !known.may_ask() {
                return;
            }
            let answer = tokio::time::timeout(LONGEST, (issuer.read)()).await;
            let answer = answer.unwrap_or_else(|_| Err("it took too long".into()));
            let now = Some(Instant::now());
            let new = match answer.and_then(|text| usable(&text)) {
                Ok(keys) => Known {
                    keys,
                    since: now,
                    tried: now,
                },
                Err(error) => {
                    tracing::warn!(issuer = issuer.name, %error, "its keys cannot be read");
                    Known {
                        keys: known.keys.clone(),
                        since: known.since,
                        tried: now,
                    }
                }
            };
            let mut known = issuer.known.write().unwrap_or_else(PoisonError::into_inner);
            *known = Arc::new(new);
        })
    }
}

impl Known {
    fn is_older(&self, than: Duration) -> bool {
        self.since.is_none_or(|since| since.elapsed() >= than)
    }

    fn may_ask(&self) -> bool {
        let pause = if self.since.is_some() {
            PAUSE
        } else {
            SHORT_PAUSE
        };
        self.tried.is_none_or(|tried| tried.elapsed() >= pause)
    }

    /// Without an id there must not be a choice.
    fn find(&self, id: Option<&str>, alg: Algorithm) -> Option<Key> {
        let fits = |key: &&Key| key.algorithm == alg && (id.is_none() || key.id.as_deref() == id);
        let mut fitting = self.keys.iter().filter(fits);
        let first = fitting.next().filter(|_| !self.is_older(LAST))?;
        (id.is_some() || fitting.next().is_none()).then(|| first.clone())
    }
}

/// The keys that a token can be signed with. An issuer may have others, also of a kind that
/// nobody knows here.
fn usable(text: &str) -> Result<Vec<Key>, CheckError> {
    #[derive(Deserialize)]
    struct Set {
        keys: Vec<serde_json::Value>,
    }
    let set: Set = serde_json::from_str(text)?;
    let keys = set.keys.into_iter().filter_map(|key| {
        let key: Jwk = serde_json::from_value(key).ok()?;
        let common = &key.common;
        let is_for_signatures = common.public_key_use.as_ref();
        let is_for_signatures = is_for_signatures.is_none_or(|it| *it == PublicKeyUse::Signature);
        let verifies = common.key_operations.as_ref();
        let verifies = verifies.is_none_or(|it| it.contains(&KeyOperations::Verify));
        let (family, usual) = match &key.algorithm {
            AlgorithmParameters::RSA(_) => (AlgorithmFamily::Rsa, Algorithm::RS256),
            AlgorithmParameters::EllipticCurve(key) => match key.curve {
                EllipticCurve::P256 => (AlgorithmFamily::Ec, Algorithm::ES256),
                EllipticCurve::P384 => (AlgorithmFamily::Ec, Algorithm::ES384),
                _ => return None,
            },
            AlgorithmParameters::OctetKeyPair(key) if key.curve == EllipticCurve::Ed25519 => {
                (AlgorithmFamily::Ed, Algorithm::EdDSA)
            }
            _ => return None,
        };
        let algorithm = match common.key_algorithm {
            Some(said) => Algorithm::try_from(said).ok()?,
            None => usual,
        };
        // The curve of a key leaves no choice, the numbers of an RSA key do.
        let fits = algorithm == usual
            || (family == AlgorithmFamily::Rsa && algorithm.family() == AlgorithmFamily::Rsa);
        (is_for_signatures && verifies && fits).then_some(Key {
            id: common.key_id.clone(),
            algorithm,
            key: DecodingKey::from_jwk(&key).ok()?,
        })
    });
    let keys: Vec<_> = keys.collect();
    if keys.is_empty() {
        return Err("no key in it can be used".into());
    }
    Ok(keys)
}

/// The token of a request. Two of them are none.
fn token(request: &Request) -> Result<&str, TokenError> {
    let mut headers = request.headers().get_all(AUTHORIZATION).iter();
    let header = headers.next().ok_or(TokenError::Missing)?;
    let said = header.to_str().ok().filter(|_| headers.next().is_none());
    let (scheme, token) = said.unwrap_or_default().split_once(' ').unwrap_or_default();
    if scheme.eq_ignore_ascii_case("bearer") {
        Ok(token.trim())
    } else {
        Err(TokenError::Missing)
    }
}

impl<S, C> FromRequest<S> for Bearer<C>
where
    S: AsRef<Tokens> + Send + Sync,
    C: DeserializeOwned + Clone + Send + Sync + 'static,
{
    fn describe(contract: &mut Contract) {
        TokenError::describe(contract);
    }

    /// It is looked at only once.
    fn keep(&self) -> Option<Self> {
        Some(self.clone())
    }

    async fn from_request(request: &mut Request, state: &Arc<S>) -> Result<Self, Response> {
        let read = match token(request) {
            Ok(token) => (**state).as_ref().read(token).await,
            Err(error) => Err(error),
        };
        read.map(Self).map_err(Reply::into_response)
    }
}

impl Reply for TokenError {
    fn describe(contract: &mut Contract) {
        contract.needs([SecurityScheme::bearer()]);
        let how = Header::new(
            WWW_AUTHENTICATE,
            "`Bearer`, and what is wrong with the token",
        );
        contract.answers(Answer::new(401, "").header(how));
        contract.refuses(503, Self::Unknown.to_string());
    }

    fn into_response(self) -> Response {
        let how = match self {
            Self::Unknown => return Problem::new(503, self.to_string()).into_response(),
            Self::Missing => "Bearer",
            Self::Expired => {
                r#"Bearer error="invalid_token", error_description="the token has expired""#
            }
            Self::Invalid => r#"Bearer error="invalid_token""#,
        };
        let mut response = Problem::new(401, self.to_string()).into_response();
        let headers = response.headers_mut();
        headers.insert(WWW_AUTHENTICATE, HeaderValue::from_static(how));
        response
    }
}

impl fmt::Display for TokenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Missing => "nobody has said who asks",
            Self::Expired => "the token has expired",
            Self::Invalid => "the token is not valid here",
            Self::Unknown => "nobody can say at the moment whether a token is valid",
        })
    }
}

impl Error for TokenError {}

impl fmt::Debug for Tokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tokens")
            .field("issuer", &self.0.name)
            .field("audience", &self.0.audience)
            .finish_non_exhaustive()
    }
}
