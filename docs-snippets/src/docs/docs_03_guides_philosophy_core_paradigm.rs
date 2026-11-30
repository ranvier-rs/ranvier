// Generated from docs/03_guides/philosophy_core_paradigm.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/philosophy_core_paradigm.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(serde::Serialize, serde::Deserialize)]
struct Request { body: String }
#[derive(serde::Serialize, serde::Deserialize)]
struct ValidRequest;
impl From<Request> for ValidRequest { fn from(_: Request) -> Self { ValidRequest } }
#[derive(serde::Serialize, serde::Deserialize)]
struct Response;
impl Response { fn new(result: u64) -> Self { Response } }
async fn compute(input: &ValidRequest) -> Result<u64, String> { todo!() }
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AppError { EmptyBody, Process(String) }
fn build() {
use ranvier::prelude::*;

#[transition]
async fn validate_input(req: Request) -> Outcome<ValidRequest, AppError> {
    if req.body.is_empty() {
        return Outcome::Fault(AppError::EmptyBody);
    }
    Outcome::Next(ValidRequest::from(req))
}

#[transition]
async fn process(input: ValidRequest) -> Outcome<Response, AppError> {
    // Business logic here
    let result = match compute(&input).await {
        Ok(result) => result,
        Err(e) => return Outcome::Fault(AppError::Process(e.to_string())),
    };
    Outcome::Next(Response::new(result))
}

// Compose:
let pipeline = Axon::typed::<Request, AppError>("pipeline")
    .then(validate_input)
    .then(process);
}
}

// docs/03_guides/philosophy_core_paradigm.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
struct UserId;
struct User;
struct Profile;
struct EnrichedUser { user: User, profile: Profile }
struct DbError;
struct Db;
impl Db { async fn get_user(&self, id: UserId) -> Result<User, DbError> { todo!() } }
async fn fetch_profile(user: &User) -> Result<Profile, DbError> { todo!() }
#[derive(Debug)]
struct AppError;
impl From<DbError> for AppError { fn from(_: DbError) -> Self { AppError } }
// Transition returns Outcome
#[transition]
async fn fetch_user(id: UserId, db: &Db) -> Outcome<User, AppError> {
    match db.get_user(id).await {
        Ok(user) => Outcome::Next(user),
        Err(e) => Outcome::Fault(AppError::from(e)),
    }
}

// Outcome::Next passes its value to the next transition as input
#[transition]
async fn enrich_user(user: User) -> Outcome<EnrichedUser, AppError> {
    // 'user' is the output of fetch_user
    let profile = match fetch_profile(&user).await {
        Ok(profile) => profile,
        Err(e) => return Outcome::Fault(AppError::from(e)),
    };
    Outcome::Next(EnrichedUser { user, profile })
}
}

// docs/03_guides/philosophy_core_paradigm.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
struct Request;
struct Response;
impl Response { fn new(body: String) -> Self { Response } }
#[derive(Debug)]
enum AuthError { MissingToken, InvalidToken, Unauthorized }
fn extract_token(req: &Request) -> Result<String, AuthError> { todo!() }
async fn validate(token: String) -> Result<AuthContext, AuthError> { todo!() }
#[transition]
async fn authenticate(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> {
    let Ok(token) = extract_token(&req) else {
        return Outcome::Fault(AuthError::MissingToken);
    };
    let Ok(auth) = validate(token).await else {
        return Outcome::Fault(AuthError::InvalidToken);
    };
    // Store AuthContext in the Bus for downstream transitions
    bus.insert(auth);
    Outcome::Next(req)
}

#[transition]
async fn authorize(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> {
    // Read AuthContext from the Bus by type
    let Ok(auth) = bus.get::<AuthContext>() else {
        return Outcome::Fault(AuthError::Unauthorized);
    };
    if !auth.has_role("admin") {
        return Outcome::Fault(AuthError::Unauthorized);
    }
    Outcome::Next(req)
}

#[transition]
async fn handle_request(req: Request, bus: &mut Bus) -> Outcome<Response, AuthError> {
    // 'req' is the previous output; AuthContext comes from the Bus
    let Ok(auth) = bus.get::<AuthContext>() else {
        return Outcome::Fault(AuthError::Unauthorized);
    };
    Outcome::Next(Response::new(format!("Hello, {}", auth.subject)))
}
}

// docs/03_guides/philosophy_core_paradigm.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(serde::Serialize, serde::Deserialize)]
struct Request;
#[derive(serde::Serialize, serde::Deserialize)]
struct Response;
#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct AuthError;
#[transition]
async fn authenticate(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> {
    todo!()
}
#[transition]
async fn authorize(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> {
    todo!()
}
#[transition]
async fn handle_request(req: Request, bus: &mut Bus) -> Outcome<Response, AuthError> {
    todo!()
}
async fn demo(request: Request) -> anyhow::Result<()> {
// Build a circuit; its Schematic is built with it
let axon = Axon::typed::<Request, AuthError>("hello")
    .then(authenticate)
    .then(authorize)
    .then(handle_request);

// Execute
let mut bus = Bus::new();
let report = axon.execute(request, &(), &mut bus).await;

// Export to JSON (for VSCode visualization)
let json = serde_json::to_string_pretty(axon.schematic())?;
std::fs::write("schematic.json", json)?;
Ok(())
}
}
