// Generated from docs/03_guides/cookbook/auth.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook/auth.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claims {
    pub sub: String,      // subject (user id)
    pub exp: usize,       // expiration time
    pub iat: usize,       // issued at
    pub role: String,     // user role
}
}

// docs/03_guides/cookbook/auth.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Claims { pub sub: String, pub exp: usize, pub iat: usize, pub role: String }
use jsonwebtoken::{encode, EncodingKey, Header};

pub fn create_jwt_token(user_id: &str, role: &str, secret: &str) -> Result<String, String> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| format!("Time error: {}", e))?
        .as_secs() as usize;

    let claims = Claims {
        sub: user_id.to_string(),
        exp: now + 3600, // 1 hour expiration
        iat: now,
        role: role.to_string(),
    };

    encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(secret.as_ref()),
    )
    .map_err(|e| format!("Token encoding error: {}", e))
}
}

// docs/03_guides/cookbook/auth.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
fn create_jwt_token(user_id: &str, role: &str, secret: &str) -> Result<String, String> { todo!() }
use ranvier::{Outcome, transition};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, JsonSchema)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

#[derive(Serialize, Deserialize)]
pub struct LoginResponse {
    pub token: String,
    pub user_id: String,
}

#[transition]
pub async fn login(
    input: LoginRequest,
    _res: &(),
    _bus: &mut ranvier_core::Bus,
) -> Outcome<LoginResponse, String> {
    // 실제 환경에서는 데이터베이스에서 사용자 확인
    if input.username == "admin" && input.password == "secret123" {
        let secret = std::env::var("JWT_SECRET").unwrap_or_else(|_| "your-secret-key".to_string());

        match create_jwt_token(&input.username, "admin", &secret) {
            Ok(token) => Outcome::Next(LoginResponse {
                token,
                user_id: input.username,
            }),
            Err(e) => Outcome::Fault(format!("Token generation failed: {}", e)),
        }
    } else {
        Outcome::Fault("Invalid credentials".to_string())
    }
}
}

// docs/03_guides/cookbook/auth.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Claims { pub sub: String, pub exp: usize, pub iat: usize, pub role: String }
use jsonwebtoken::{decode, DecodingKey, Validation};

pub fn verify_jwt_token(token: &str, secret: &str) -> Result<Claims, String> {
    decode::<Claims>(
        token,
        &DecodingKey::from_secret(secret.as_ref()),
        &Validation::default(),
    )
    .map(|token_data| token_data.claims)
    .map_err(|e| format!("Token validation error: {}", e))
}
}

// docs/03_guides/cookbook/auth.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Claims { pub sub: String, pub exp: usize, pub iat: usize, pub role: String }
fn verify_jwt_token(token: &str, secret: &str) -> Result<Claims, String> { todo!() }
use ranvier_core::Bus;

pub fn inject_claims_to_bus(token: &str, secret: &str, bus: &mut Bus) -> Result<(), String> {
    let claims = verify_jwt_token(token, secret)?;
    bus.insert(claims);
    Ok(())
}
}

// docs/03_guides/cookbook/auth.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Claims { pub sub: String, pub exp: usize, pub iat: usize, pub role: String }
fn verify_jwt_token(token: &str, secret: &str) -> Result<Claims, String> { todo!() }
use ranvier::{HttpIngress, Ranvier};

async fn setup_auth_middleware() -> HttpIngress<()> {
    let secret = std::env::var("JWT_SECRET").unwrap_or_else(|_| "your-secret-key".to_string());

    Ranvier::http()
        .bus_injector(move |parts, bus| {
            if let Some(auth_header) = parts.headers.get("authorization") {
                if let Ok(value) = auth_header.to_str() {
                    // "Bearer <token>" 형식에서 토큰 추출
                    if let Some(token) = value.strip_prefix("Bearer ") {
                        // 토큰 검증 및 claims를 Bus에 저장
                        if let Ok(claims) = verify_jwt_token(token, &secret) {
                            bus.insert(claims);
                        }
                    }
                }
            }
        })
}
}

// docs/03_guides/cookbook/auth.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::{Outcome, transition};
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Claims { pub sub: String, pub exp: usize, pub iat: usize, pub role: String }
#[derive(Serialize)]
pub struct ProfileResponse {
    pub user_id: String,
    pub role: String,
    pub message: String,
}

#[transition]
pub async fn get_profile(
    _input: (),
    _res: &(),
    bus: &mut ranvier_core::Bus,
) -> Outcome<ProfileResponse, String> {
    // Bus에서 Claims 읽기
    match bus.get_cloned::<Claims>() {
        Ok(claims) => {
            Outcome::Next(ProfileResponse {
                user_id: claims.sub.clone(),
                role: claims.role.clone(),
                message: format!("Welcome, {}!", claims.sub),
            })
        }
        Err(_) => Outcome::Fault("Unauthorized: No valid token provided".to_string()),
    }
}
}

// docs/03_guides/cookbook/auth.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Claims { pub sub: String, pub exp: usize, pub iat: usize, pub role: String }
pub fn require_role(bus: &ranvier_core::Bus, required_role: &str) -> Result<Claims, String> {
    match bus.get_cloned::<Claims>() {
        Ok(claims) => {
            if claims.role == required_role {
                Ok(claims)
            } else {
                Err(format!("Forbidden: Required role '{}', but user has '{}'", required_role, claims.role))
            }
        }
        Err(_) => Err("Unauthorized: No authentication token".to_string()),
    }
}

pub fn has_any_role(bus: &ranvier_core::Bus, allowed_roles: &[&str]) -> Result<Claims, String> {
    match bus.get_cloned::<Claims>() {
        Ok(claims) => {
            if allowed_roles.contains(&claims.role.as_str()) {
                Ok(claims)
            } else {
                Err(format!("Forbidden: User role '{}' not in allowed roles", claims.role))
            }
        }
        Err(_) => Err("Unauthorized: No authentication token".to_string()),
    }
}
}

// docs/03_guides/cookbook/auth.md block 09
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::{Outcome, transition};
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Claims { pub sub: String, pub exp: usize, pub iat: usize, pub role: String }
fn require_role(bus: &ranvier_core::Bus, required_role: &str) -> Result<Claims, String> { todo!() }
fn has_any_role(bus: &ranvier_core::Bus, allowed_roles: &[&str]) -> Result<Claims, String> { todo!() }
#[derive(Serialize)]
pub struct AdminData {
    pub stats: String,
    pub user_count: u32,
}

#[transition]
pub async fn admin_dashboard(
    _input: (),
    _res: &(),
    bus: &mut ranvier_core::Bus,
) -> Outcome<AdminData, String> {
    // admin 역할 필수
    match require_role(bus, "admin") {
        Ok(_claims) => {
            Outcome::Next(AdminData {
                stats: "System operational".to_string(),
                user_count: 42,
            })
        }
        Err(e) => Outcome::Fault(e),
    }
}
}

// docs/03_guides/cookbook/auth.md block 10
#[rustfmt::skip]
mod b10 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::{Outcome, transition};
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Claims { pub sub: String, pub exp: usize, pub iat: usize, pub role: String }
fn require_role(bus: &ranvier_core::Bus, required_role: &str) -> Result<Claims, String> { todo!() }
fn has_any_role(bus: &ranvier_core::Bus, allowed_roles: &[&str]) -> Result<Claims, String> { todo!() }
#[derive(Serialize)]
pub struct ReportData {
    pub report_type: String,
    pub data: Vec<String>,
}

#[transition]
pub async fn generate_report(
    _input: (),
    _res: &(),
    bus: &mut ranvier_core::Bus,
) -> Outcome<ReportData, String> {
    // admin 또는 manager 역할 허용
    match has_any_role(bus, &["admin", "manager"]) {
        Ok(_claims) => {
            Outcome::Next(ReportData {
                report_type: "monthly".to_string(),
                data: vec!["item1".to_string(), "item2".to_string()],
            })
        }
        Err(e) => Outcome::Fault(e),
    }
}
}

// docs/03_guides/cookbook/auth.md block 11
#[rustfmt::skip]
mod b11 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::{Axon, Ranvier, transition};
use ranvier_core::{Bus, Outcome};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use jsonwebtoken::{decode, encode, DecodingKey, EncodingKey, Header, Validation};

// ============================================================================
// Claims & Auth Types
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claims {
    pub sub: String,
    pub exp: usize,
    pub iat: usize,
    pub role: String,
}

#[derive(Serialize, Deserialize, JsonSchema)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

#[derive(Serialize, Deserialize)]
pub struct LoginResponse {
    pub token: String,
    pub user_id: String,
}

#[derive(Serialize, Deserialize)]
pub struct ProfileResponse {
    pub user_id: String,
    pub role: String,
    pub message: String,
}

#[derive(Serialize, Deserialize)]
pub struct AdminData {
    pub stats: String,
    pub user_count: u32,
}

// ============================================================================
// JWT Functions
// ============================================================================

pub fn create_jwt_token(user_id: &str, role: &str, secret: &str) -> Result<String, String> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| format!("Time error: {}", e))?
        .as_secs() as usize;

    let claims = Claims {
        sub: user_id.to_string(),
        exp: now + 3600,
        iat: now,
        role: role.to_string(),
    };

    encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(secret.as_ref()),
    )
    .map_err(|e| format!("Token encoding error: {}", e))
}

pub fn verify_jwt_token(token: &str, secret: &str) -> Result<Claims, String> {
    decode::<Claims>(
        token,
        &DecodingKey::from_secret(secret.as_ref()),
        &Validation::default(),
    )
    .map(|token_data| token_data.claims)
    .map_err(|e| format!("Token validation error: {}", e))
}

pub fn require_role(bus: &Bus, required_role: &str) -> Result<Claims, String> {
    match bus.get_cloned::<Claims>() {
        Ok(claims) => {
            if claims.role == required_role {
                Ok(claims)
            } else {
                Err(format!("Forbidden: Required role '{}', but user has '{}'", required_role, claims.role))
            }
        }
        Err(_) => Err("Unauthorized: No authentication token".to_string()),
    }
}

// ============================================================================
// Transitions
// ============================================================================

#[transition]
pub async fn login(
    input: LoginRequest,
    _res: &(),
    _bus: &mut Bus,
) -> Outcome<LoginResponse, String> {
    let secret = std::env::var("JWT_SECRET").unwrap_or_else(|_| "your-secret-key".to_string());

    // 간단한 인증 로직 (실제로는 데이터베이스 확인 필요)
    let (is_valid, role) = match input.username.as_str() {
        "admin" if input.password == "admin123" => (true, "admin"),
        "user" if input.password == "user123" => (true, "user"),
        _ => (false, ""),
    };

    if is_valid {
        match create_jwt_token(&input.username, role, &secret) {
            Ok(token) => Outcome::Next(LoginResponse {
                token,
                user_id: input.username,
            }),
            Err(e) => Outcome::Fault(format!("Token generation failed: {}", e)),
        }
    } else {
        Outcome::Fault("Invalid credentials".to_string())
    }
}

#[transition]
pub async fn get_profile(
    _input: (),
    _res: &(),
    bus: &mut Bus,
) -> Outcome<ProfileResponse, String> {
    match bus.get_cloned::<Claims>() {
        Ok(claims) => {
            Outcome::Next(ProfileResponse {
                user_id: claims.sub.clone(),
                role: claims.role.clone(),
                message: format!("Welcome, {}!", claims.sub),
            })
        }
        Err(_) => Outcome::Fault("Unauthorized: No valid token provided".to_string()),
    }
}

#[transition]
pub async fn admin_dashboard(
    _input: (),
    _res: &(),
    bus: &mut Bus,
) -> Outcome<AdminData, String> {
    match require_role(bus, "admin") {
        Ok(_claims) => {
            Outcome::Next(AdminData {
                stats: "System operational".to_string(),
                user_count: 42,
            })
        }
        Err(e) => Outcome::Fault(e),
    }
}

// ============================================================================
// Main Application
// ============================================================================

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let secret = std::env::var("JWT_SECRET").unwrap_or_else(|_| "your-secret-key".to_string());

    let login_circuit = Axon::typed::<LoginRequest, String>("login").then(login);
    let profile_circuit = Axon::simple::<String>("profile").then(get_profile);
    let admin_circuit = Axon::simple::<String>("admin-dashboard").then(admin_dashboard);

    println!("Auth server running on http://127.0.0.1:3000");
    println!("Test users: admin/admin123, user/user123");

    Ranvier::http()
        .bind("127.0.0.1:3000")
        .bus_injector(move |parts, bus| {
            if let Some(auth_header) = parts.headers.get("authorization") {
                if let Ok(value) = auth_header.to_str() {
                    if let Some(token) = value.strip_prefix("Bearer ") {
                        if let Ok(claims) = verify_jwt_token(token, &secret) {
                            bus.insert(claims);
                        }
                    }
                }
            }
        })
        .post_typed_json_out("/login", login_circuit)
        .get_json_out("/profile", profile_circuit)
        .get_json_out("/admin/dashboard", admin_circuit)
        .run(())
        .await
}
}

// docs/03_guides/cookbook/auth.md block 12
#[rustfmt::skip]
mod b12 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Claims { pub sub: String, pub exp: usize, pub iat: usize, pub role: String }
fn _example(user_id: &str, role: &str, now: usize) {
let claims = Claims {
    sub: user_id.to_string(),
    exp: now + 900,  // 15분 (짧은 만료 시간 권장)
    iat: now,
    role: role.to_string(),
};
}
}

// docs/03_guides/cookbook/auth.md block 14
#[rustfmt::skip]
mod b14 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use jsonwebtoken::{encode, EncodingKey, Header};
use serde::Serialize;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Claims { pub sub: String, pub exp: usize, pub iat: usize, pub role: String }
fn create_jwt_token(user_id: &str, role: &str, secret: &str) -> Result<String, String> { todo!() }
#[derive(Serialize)]
pub struct TokenPair {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: usize,
}

pub fn create_token_pair(user_id: &str, role: &str, secret: &str) -> Result<TokenPair, String> {
    let access_token = create_jwt_token(user_id, role, secret)?;
    let refresh_token = create_refresh_token(user_id, secret)?;

    Ok(TokenPair {
        access_token,
        refresh_token,
        expires_in: 900, // 15분
    })
}

fn create_refresh_token(user_id: &str, secret: &str) -> Result<String, String> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| format!("Time error: {}", e))?
        .as_secs() as usize;

    let claims = Claims {
        sub: user_id.to_string(),
        exp: now + 604800, // 7일
        iat: now,
        role: "refresh".to_string(),
    };

    encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(secret.as_ref()),
    )
    .map_err(|e| format!("Token encoding error: {}", e))
}
}
