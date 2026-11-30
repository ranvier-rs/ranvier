// Generated from docs/03_guides/cookbook/deploy.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook/deploy.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[transition]
async fn list_users() -> Outcome<String, String> {
    todo!()
}
#[transition]
async fn get_user() -> Outcome<String, String> {
    todo!()
}
use ranvier::prelude::*;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // 설정 파일 로드 (ranvier.toml + RANVIER_* 환경 변수)
    let config = RanvierConfig::load()?;

    // 로깅 초기화
    config.init_logging();

    // 서버 시작 (bind 주소와 shutdown timeout은 config에서 읽음)
    Ranvier::http()
        .config(&config)
        .health_endpoint("/health")
        .readiness_liveness_default()
        .get("/api/users", Axon::simple::<String>("list-users").then(list_users))
        .get("/api/users/:id", Axon::simple::<String>("get-user").then(get_user))
        .run(())
        .await
}
}

// docs/03_guides/cookbook/deploy.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[transition]
async fn list_users() -> Outcome<String, String> {
    todo!()
}
use ranvier::prelude::*;

async fn check_database(pool: sqlx::PgPool) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT 1").execute(&pool).await?;
    Ok(())
}

async fn check_redis(client: redis::Client) -> Result<(), redis::RedisError> {
    let mut conn = client.get_multiplexed_async_connection().await?;
    let _pong: String = redis::cmd("PING").query_async(&mut conn).await?;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let config = RanvierConfig::load()?;
    config.init_logging();

    // 데이터베이스 연결
    let db_pool = sqlx::PgPool::connect(&std::env::var("RANVIER_DATABASE_URL")?).await?;

    // Redis 클라이언트
    let redis_client = redis::Client::open(std::env::var("RANVIER_REDIS_URL")?)?;

    Ranvier::http()
        .config(&config)
        // 기본 헬스 엔드포인트 (등록된 체크 결과를 JSON으로 반환)
        .health_endpoint("/health")
        // Readiness 프로브 (트래픽 받을 준비되었는지) / Liveness 프로브 (서버 살아있는지 확인)
        .readiness_liveness("/health/readiness", "/health/liveness")
        // 커스텀 헬스체크 추가
        .health_check("database", move |_| check_database(db_pool.clone()))
        .health_check("redis", move |_| check_redis(redis_client.clone()))
        // API 라우트
        .get("/api/users", Axon::simple::<String>("list-users").then(list_users))
        .run(())
        .await
}
}

// docs/03_guides/cookbook/deploy.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
async fn run_server() -> Result<()> { todo!() }
use anyhow::Result;
use clap::{Parser, Subcommand};
use std::time::Duration;

#[derive(Parser)]
#[command(name = "my-app")]
#[command(about = "Ranvier application")]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Run health check
    Healthcheck,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Some(Commands::Healthcheck) => {
            run_healthcheck().await
        }
        None => {
            run_server().await
        }
    }
}

async fn run_healthcheck() -> Result<()> {
    let client = reqwest::Client::new();

    match client
        .get("http://localhost:3000/health/liveness")
        .timeout(Duration::from_secs(5))
        .send()
        .await
    {
        Ok(response) if response.status().is_success() => {
            std::process::exit(0);
        }
        _ => {
            std::process::exit(1);
        }
    }
}
}

// docs/03_guides/cookbook/deploy.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
async fn run_server(config: RanvierConfig) -> Result<()> { todo!() }
use anyhow::Result;
use dotenvy::dotenv;
use ranvier::prelude::*;

#[tokio::main]
async fn main() -> Result<()> {
    // 환경별 .env 파일 로드
    let profile = std::env::var("RANVIER_PROFILE").unwrap_or_else(|_| "dev".to_string());
    match profile.as_str() {
        "prod" => {
            dotenvy::from_filename(".env.prod").ok();
        }
        "staging" => {
            dotenvy::from_filename(".env.staging").ok();
        }
        _ => {
            dotenv().ok();
        }
    }

    // 설정 로드 및 검증
    let config = RanvierConfig::load()
        .expect("Failed to load configuration");

    // 필수 환경 변수 검증
    validate_required_env_vars(&profile, &config)?;

    config.init_logging();

    tracing::info!("Starting application with profile: {}", profile);

    run_server(config).await
}

fn validate_required_env_vars(profile: &str, config: &RanvierConfig) -> Result<()> {
    if profile == "prod" {
        if std::env::var("RANVIER_DATABASE_URL").map_or(true, |url| url.is_empty()) {
            return Err(anyhow::anyhow!("RANVIER_DATABASE_URL is required in production"));
        }
        if config.tls.enabled && config.tls.cert_path.is_empty() {
            return Err(anyhow::anyhow!("TLS cert path is required when TLS is enabled"));
        }
    }
    Ok(())
}
}

// docs/03_guides/cookbook/deploy.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
mod config {
    pub struct AppConfig { pub profile: String, pub server: AppServerConfig, pub logging: AppLoggingConfig, pub database_url: String, pub redis_url: String }
    pub struct AppServerConfig { pub host: String, pub port: u16, pub shutdown_timeout_secs: u64 }
    pub struct AppLoggingConfig { pub format: String, pub level: String }
    impl AppConfig { pub fn load() -> anyhow::Result<Self> { todo!() } }
}
mod db {
    pub async fn create_pool(database_url: &str) -> anyhow::Result<sqlx::PgPool> { todo!() }
}
mod handlers {
    pub mod health {
        pub async fn check_database(pool: sqlx::PgPool) -> Result<(), sqlx::Error> { todo!() }
        pub async fn check_redis(client: redis::Client) -> Result<(), redis::RedisError> { todo!() }
    }
    pub mod users {
        use ranvier::prelude::*;
        #[derive(serde::Serialize, serde::Deserialize)]
        pub struct User { pub id: i32 }
        #[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
        pub struct CreateUser { pub name: String }
        #[transition]
        pub async fn list() -> Outcome<Vec<User>, String> {
            todo!()
        }
        #[transition]
        pub async fn get() -> Outcome<User, String> {
            todo!()
        }
        #[transition]
        pub async fn create(input: CreateUser) -> Outcome<User, String> {
            todo!()
        }
        #[transition]
        pub async fn update(input: CreateUser) -> Outcome<User, String> {
            todo!()
        }
        #[transition]
        pub async fn delete() -> Outcome<serde_json::Value, String> {
            todo!()
        }
    }
}
use anyhow::Result;
use clap::{Parser, Subcommand};
use dotenvy::dotenv;
use ranvier::prelude::*;
use std::time::Duration;

use config::AppConfig;
use handlers::health::{check_database, check_redis};
use handlers::users;

#[derive(Parser)]
#[command(name = "my-ranvier-app")]
#[command(version = "0.43.0")]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Run health check
    Healthcheck,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Some(Commands::Healthcheck) => run_healthcheck().await,
        None => run_server().await,
    }
}

async fn run_server() -> Result<()> {
    // 환경 변수 로드
    load_env_vars();

    // 설정 로드
    let config = AppConfig::load()?;

    // 로깅 초기화
    init_logging(&config);

    tracing::info!(
        profile = %config.profile,
        host = %config.server.host,
        port = config.server.port,
        "Starting Ranvier application"
    );

    // 데이터베이스 연결
    let db_pool = db::create_pool(&config.database_url).await?;

    // Redis 클라이언트
    let redis_client = redis::Client::open(config.redis_url.clone())?;

    // 서버 시작
    let pool = db_pool.clone();
    Ranvier::http()
        .bind(format!("{}:{}", config.server.host, config.server.port))
        .graceful_shutdown(Duration::from_secs(config.server.shutdown_timeout_secs))
        // 모든 요청의 Bus에 DB pool 주입
        .bus_injector(move |_parts, bus| bus.insert(pool.clone()))
        // 헬스체크 설정
        .health_endpoint("/health")
        .readiness_liveness("/health/readiness", "/health/liveness")
        .health_check("database", move |_| check_database(db_pool.clone()))
        .health_check("redis", move |_| check_redis(redis_client.clone()))
        // API 라우트
        .get_json_out("/api/users", Axon::simple::<String>("list-users").then(users::list))
        .post_typed_json_out(
            "/api/users",
            Axon::typed::<users::CreateUser, String>("create-user").then(users::create),
        )
        .get_json_out("/api/users/:id", Axon::simple::<String>("get-user").then(users::get))
        .put_typed_json_out(
            "/api/users/:id",
            Axon::typed::<users::CreateUser, String>("update-user").then(users::update),
        )
        .delete_json_out("/api/users/:id", Axon::simple::<String>("delete-user").then(users::delete))
        .run(())
        .await
        .map_err(|e| anyhow::anyhow!(e))?;

    tracing::info!("Server shut down gracefully");
    Ok(())
}

async fn run_healthcheck() -> Result<()> {
    let port = std::env::var("RANVIER_SERVER_PORT")
        .unwrap_or_else(|_| "3000".to_string());

    let url = format!("http://localhost:{}/health/liveness", port);

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()?;

    match client.get(&url).send().await {
        Ok(response) if response.status().is_success() => {
            std::process::exit(0);
        }
        Ok(response) => {
            eprintln!("Health check failed with status: {}", response.status());
            std::process::exit(1);
        }
        Err(e) => {
            eprintln!("Health check failed: {}", e);
            std::process::exit(1);
        }
    }
}

fn load_env_vars() {
    match std::env::var("RANVIER_PROFILE").as_deref() {
        Ok("prod") => {
            dotenvy::from_filename(".env.prod").ok();
        }
        Ok("staging") => {
            dotenvy::from_filename(".env.staging").ok();
        }
        _ => {
            dotenv().ok();
        }
    }
}

fn init_logging(config: &AppConfig) {
    use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

    let env_filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(&config.logging.level));

    if config.logging.format == "json" {
        tracing_subscriber::registry()
            .with(env_filter)
            .with(tracing_subscriber::fmt::layer().json())
            .init();
    } else {
        tracing_subscriber::registry()
            .with(env_filter)
            .with(tracing_subscriber::fmt::layer().pretty())
            .init();
    }
}
}

// docs/03_guides/cookbook/deploy.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use serde::{Deserialize, Serialize};
use std::env;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub profile: String,
    pub server: AppServerConfig,
    pub logging: AppLoggingConfig,
    pub database_url: String,
    pub redis_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppServerConfig {
    pub host: String,
    pub port: u16,
    pub shutdown_timeout_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppLoggingConfig {
    pub format: String,
    pub level: String,
}

impl AppConfig {
    pub fn load() -> anyhow::Result<Self> {
        let profile = env::var("RANVIER_PROFILE").unwrap_or_else(|_| "dev".to_string());

        let server = AppServerConfig {
            host: env::var("RANVIER_SERVER_HOST").unwrap_or_else(|_| "0.0.0.0".to_string()),
            port: env::var("RANVIER_SERVER_PORT")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(3000),
            shutdown_timeout_secs: 30,
        };

        let logging = AppLoggingConfig {
            format: env::var("RANVIER_LOGGING_FORMAT").unwrap_or_else(|_| "pretty".to_string()),
            level: env::var("RANVIER_LOGGING_LEVEL").unwrap_or_else(|_| "info".to_string()),
        };

        let database_url = env::var("RANVIER_DATABASE_URL")
            .expect("RANVIER_DATABASE_URL must be set");

        let redis_url = env::var("RANVIER_REDIS_URL")
            .unwrap_or_else(|_| "redis://localhost:6379".to_string());

        Ok(Self {
            profile,
            server,
            logging,
            database_url,
            redis_url,
        })
    }
}
}

// docs/03_guides/cookbook/deploy.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;

#[derive(Debug, Serialize, Deserialize, sqlx::FromRow)]
pub struct User {
    pub id: i32,
    pub name: String,
    pub email: String,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct CreateUser {
    pub name: String,
    pub email: String,
}

#[transition]
pub async fn list(bus: &mut Bus) -> Outcome<Vec<User>, String> {
    let pool = try_outcome!(bus.get_cloned::<PgPool>());
    let users = try_outcome!(
        sqlx::query_as::<_, User>("SELECT id, name, email FROM users")
            .fetch_all(&pool)
            .await
    );

    Outcome::Next(users)
}

#[transition]
pub async fn get(bus: &mut Bus) -> Outcome<User, String> {
    let pool = try_outcome!(bus.get_cloned::<PgPool>());
    let id: i32 = try_outcome!(bus.path_param("id"));
    let user = try_outcome!(
        sqlx::query_as::<_, User>("SELECT id, name, email FROM users WHERE id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
    );

    Outcome::Next(user)
}

#[transition]
pub async fn create(input: CreateUser, bus: &mut Bus) -> Outcome<User, String> {
    let pool = try_outcome!(bus.get_cloned::<PgPool>());
    let user = try_outcome!(
        sqlx::query_as::<_, User>(
            "INSERT INTO users (name, email) VALUES ($1, $2) RETURNING id, name, email",
        )
        .bind(input.name)
        .bind(input.email)
        .fetch_one(&pool)
        .await
    );

    Outcome::Next(user)
}

#[transition]
pub async fn update(input: CreateUser, bus: &mut Bus) -> Outcome<User, String> {
    let pool = try_outcome!(bus.get_cloned::<PgPool>());
    let id: i32 = try_outcome!(bus.path_param("id"));
    let user = try_outcome!(
        sqlx::query_as::<_, User>(
            "UPDATE users SET name = $1, email = $2 WHERE id = $3 RETURNING id, name, email",
        )
        .bind(input.name)
        .bind(input.email)
        .bind(id)
        .fetch_one(&pool)
        .await
    );

    Outcome::Next(user)
}

#[transition]
pub async fn delete(bus: &mut Bus) -> Outcome<serde_json::Value, String> {
    let pool = try_outcome!(bus.get_cloned::<PgPool>());
    let id: i32 = try_outcome!(bus.path_param("id"));
    try_outcome!(
        sqlx::query("DELETE FROM users WHERE id = $1")
            .bind(id)
            .execute(&pool)
            .await
    );

    Outcome::Next(serde_json::json!({ "deleted": id }))
}
}

// docs/03_guides/cookbook/deploy.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use redis::Client as RedisClient;
use sqlx::PgPool;

/// `HttpIngress::health_check("database", ...)`에 등록하는 DB 체크
pub async fn check_database(pool: PgPool) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT 1").execute(&pool).await?;
    Ok(())
}

/// `HttpIngress::health_check("redis", ...)`에 등록하는 Redis 체크
pub async fn check_redis(client: RedisClient) -> Result<(), redis::RedisError> {
    let mut conn = client.get_multiplexed_async_connection().await?;
    let _pong: String = redis::cmd("PING").query_async(&mut conn).await?;
    Ok(())
}
}

// docs/03_guides/cookbook/deploy.md block 09
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use sqlx::{postgres::PgPoolOptions, PgPool};
use std::time::Duration;

pub async fn create_pool(database_url: &str) -> anyhow::Result<PgPool> {
    let pool = PgPoolOptions::new()
        .max_connections(20)
        .min_connections(5)
        .acquire_timeout(Duration::from_secs(30))
        .connect(database_url)
        .await?;

    tracing::info!("Database connection pool created");

    Ok(pool)
}
}
