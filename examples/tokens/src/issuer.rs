//! It only pretends to be one, for trying the example. Take a real one: a service, or a
//! program that others have written and look after.

use crate::AUDIENCE;
use jsonwebtoken::jwk::Jwk;
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use ranvier_http::{Path, Problem, Query, Routes, State, Untyped};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::error::Error;
use std::time::SystemTime;

pub(crate) struct Issuer {
    name: String,
    key: EncodingKey,
    /// What everybody may know of the key.
    shown: Value,
}

impl Issuer {
    pub(crate) fn new(name: &str) -> Result<Self, Box<dyn Error + Send + Sync>> {
        let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)?.serialize_der();
        let key = EncodingKey::from_ec_der(&key);
        let mut shown = Jwk::from_encoding_key(&key, Algorithm::ES256)?;
        shown.common.key_id = Some("1".to_owned());
        Ok(Self {
            name: name.to_owned(),
            key,
            shown: json!({ "keys": [shown] }),
        })
    }

    pub(crate) fn token(&self, who: &str, scope: &str) -> jsonwebtoken::errors::Result<String> {
        let mut header = Header::new(Algorithm::ES256);
        header.kid = Some("1".to_owned());
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
        let claims = json!({
            "iss": self.name,
            "aud": AUDIENCE,
            "sub": who,
            "scope": scope,
            "exp": now.unwrap_or_default().as_secs() + 600,
        });
        jsonwebtoken::encode(&header, &claims, &self.key)
    }
}

#[derive(Deserialize, JsonSchema)]
struct Wanted {
    #[serde(default)]
    scope: String,
}

async fn token(
    State(issuer): State<Issuer>,
    Path(who): Path<String>,
    Query(wanted): Query<Wanted>,
) -> Result<String, Problem> {
    let token = issuer.token(&who, &wanted.scope);
    token.map_err(|error| Problem::new(500, error.to_string()))
}

async fn keys(State(issuer): State<Issuer>) -> Untyped<Value> {
    Untyped(issuer.shown.clone())
}

pub(crate) fn routes() -> Routes<Issuer> {
    Routes::new()
        .post("/tokens/{who}", token)
        .get("/keys", keys)
}
