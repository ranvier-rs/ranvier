// Generated from docs/04_tutorials/quickstart_auth.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/04_tutorials/quickstart_auth.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use jsonwebtoken::{encode, EncodingKey, Header};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

const JWT_SECRET: &str = "my-secret-key";

#[derive(Serialize, Deserialize)]
struct Claims {
    sub: String,
    roles: Vec<String>,
    exp: usize,
}

fn issue_token(subject: &str, roles: Vec<&str>) -> String {
    let exp = SystemTime::now()
        .duration_since(UNIX_EPOCH).unwrap().as_secs() as usize + 3600;

    encode(
        &Header::default(),
        &Claims { sub: subject.into(), roles: roles.iter().map(|r| r.to_string()).collect(), exp },
        &EncodingKey::from_secret(JWT_SECRET.as_bytes()),
    ).unwrap()
}
}

// docs/04_tutorials/quickstart_auth.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
const JWT_SECRET: &str = "my-secret-key";
#[derive(serde::Deserialize)]
struct Claims { sub: String, roles: Vec<String>, exp: usize }
use jsonwebtoken::{decode, DecodingKey, Validation};
use ranvier::prelude::*;

// Public route — no auth required
#[derive(Clone)]
struct PublicHandler;
#[async_trait::async_trait]
impl Transition<(), String> for PublicHandler {
    type Error = Never;
    type Resources = ();
    async fn run(&self, _: (), _: &(), _: &mut Bus) -> Outcome<String, Never> {
        Outcome::next("Hello, public!".to_string())
    }
}

// Admin route — requires 'admin' role (enforced by the guard in Step 4)
#[derive(Clone)]
struct AdminHandler;
#[async_trait::async_trait]
impl Transition<(), String> for AdminHandler {
    type Error = Never;
    type Resources = ();
    async fn run(&self, _: (), _: &(), bus: &mut Bus) -> Outcome<String, Never> {
        let subject = bus
            .get_cloned::<IamIdentity>()
            .map(|identity| identity.subject)
            .unwrap_or_default();
        Outcome::next(format!("Hello, admin {}!", subject))
    }
}

// Verify the JWT from the Authorization header and map its claims to an IamIdentity
fn verify_jwt(authorization: &str) -> Result<IamIdentity, String> {
    let token = authorization
        .strip_prefix("Bearer ")
        .ok_or_else(|| "expected Bearer scheme".to_string())?;
    let data = decode::<Claims>(
        token,
        &DecodingKey::from_secret(JWT_SECRET.as_bytes()),
        &Validation::default(),
    )
    .map_err(|_| "invalid token".to_string())?;
    Ok(IamIdentity::new(data.claims.sub).with_roles(data.claims.roles))
}
}

// docs/04_tutorials/quickstart_auth.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[transition]
async fn PublicHandler() -> Outcome<String, Never> {
    todo!()
}
#[transition]
async fn AdminHandler() -> Outcome<String, Never> {
    todo!()
}
fn issue_token(subject: &str, roles: Vec<&str>) -> String { todo!() }
fn verify_jwt(authorization: &str) -> Result<IamIdentity, String> { todo!() }
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt::init();

    let admin_token = issue_token("alice", vec!["admin"]);
    println!("Test with: curl -H 'Authorization: Bearer {admin_token}' http://127.0.0.1:3000/admin");

    let public  = Axon::<(), (), Never>::new("public").then(PublicHandler);
    let admin   = Axon::<(), (), Never>::new("admin").then(AdminHandler);

    Ranvier::http::<()>()
        .bind("127.0.0.1:3000")
        .route("/", public)
        .group("/admin", |admin_routes| {
            admin_routes
                .guard(
                    AuthGuard::<()>::custom(verify_jwt)
                        .with_policy(IamPolicy::RequireRole("admin".into())),
                )
                .get("", admin)
        })
        .run(())
        .await
        .map_err(|e| anyhow::anyhow!("{}", e))?;

    Ok(())
}
}
