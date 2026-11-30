// Generated from docs/03_guides/cookbook/database.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook/database.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use sqlx::postgres::PgPoolOptions;
use std::time::Duration;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // 데이터베이스 연결 풀 생성
    let database_url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgresql://user:password@localhost/mydb".to_string());

    let pool = PgPoolOptions::new()
        .max_connections(5)
        .acquire_timeout(Duration::from_secs(3))
        .connect(&database_url)
        .await?;

    // 연결 테스트
    sqlx::query("SELECT 1")
        .execute(&pool)
        .await?;

    println!("Database connected successfully");

    Ok(())
}
}

// docs/03_guides/cookbook/database.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use sqlx::PgPool;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let database_url = std::env::var("DATABASE_URL")?;
    let pool = PgPool::connect(&database_url).await?;

    // 클론을 위한 로컬 변수
    let db = pool.clone();

    Ranvier::http()
        .bind("127.0.0.1:3000")
        .bus_injector(move |_parts, bus| {
            // 모든 요청의 Bus에 pool 주입
            bus.insert(db.clone());
        })
        .get("/api/health", Axon::simple::<String>("health").then(health_check))
        .get("/api/users", Axon::simple::<String>("list_users").then(list_users))
        .post_typed("/api/users", Axon::typed::<CreateUserInput, String>("create_user").then(create_user))
        .run(())
        .await?;

    Ok(())
}

#[transition]
async fn health_check(
    _input: (),
    _res: &(),
    bus: &mut ranvier_core::Bus,
) -> Outcome<String, String> {
    let pool = bus.get_cloned::<PgPool>().expect("DB pool not found");

    match sqlx::query("SELECT 1").execute(&pool).await {
        Ok(_) => Outcome::Next("Database healthy".to_string()),
        Err(e) => Outcome::Fault(format!("Database error: {}", e)),
    }
}

#[transition]
async fn list_users(
    _input: (),
    _res: &(),
    bus: &mut ranvier_core::Bus,
) -> Outcome<serde_json::Value, String> {
    let pool = bus.get_cloned::<PgPool>().expect("DB pool not found");

    #[derive(sqlx::FromRow, serde::Serialize)]
    struct User {
        id: i32,
        name: String,
        email: String,
    }

    let users = try_outcome!(
        sqlx::query_as::<_, User>("SELECT id, name, email FROM users ORDER BY id")
            .fetch_all(&pool)
            .await
    );

    Outcome::Next(serde_json::json!({ "users": users }))
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
struct CreateUserInput {
    name: String,
    email: String,
}

#[transition]
async fn create_user(
    input: CreateUserInput,
    _res: &(),
    bus: &mut ranvier_core::Bus,
) -> Outcome<serde_json::Value, String> {
    let pool = bus.get_cloned::<PgPool>().expect("DB pool not found");

    let id: i32 = try_outcome!(
        sqlx::query_scalar("INSERT INTO users (name, email) VALUES ($1, $2) RETURNING id")
            .bind(&input.name)
            .bind(&input.email)
            .fetch_one(&pool)
            .await
    );

    Outcome::Next(serde_json::json!({
        "id": id,
        "name": input.name,
        "email": input.email
    }))
}
}

// docs/03_guides/cookbook/database.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use sqlx::PgPool;
use ranvier_core::Bus;

fn get_pool(bus: &Bus) -> Result<PgPool, String> {
    bus.get_cloned::<PgPool>()
        .map_err(|_| "Database pool not found in Bus".to_string())
}

#[transition]
async fn my_transition(
    input: (),
    _res: &(),
    bus: &mut Bus,
) -> Outcome<String, String> {
    let pool = try_outcome!(get_pool(bus));

    // pool 사용
    let count: (i64,) = try_outcome!(
        sqlx::query_as("SELECT COUNT(*) FROM users")
            .fetch_one(&pool)
            .await
    );

    Outcome::Next(format!("Total users: {}", count.0))
}
}

// docs/03_guides/cookbook/database.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use sqlx::{PgPool, Postgres, Transaction};

#[derive(serde::Deserialize)]
struct TransferInput {
    from_user_id: i32,
    to_user_id: i32,
    amount: i64,
}

#[transition]
async fn transfer_credits(
    input: TransferInput,
    _res: &(),
    bus: &mut ranvier_core::Bus,
) -> Outcome<serde_json::Value, String> {
    let pool = bus.get_cloned::<PgPool>().expect("DB pool");

    // 트랜잭션 시작
    let mut tx: Transaction<Postgres> =
        try_outcome!(pool.begin().await, "Failed to begin transaction");

    // 1. 출금
    let result = try_outcome!(
        sqlx::query(
            "UPDATE users SET credits = credits - $1 WHERE id = $2 AND credits >= $1 RETURNING credits",
        )
        .bind(input.amount)
        .bind(input.from_user_id)
        .fetch_optional(&mut *tx)
        .await
    );

    if result.is_none() {
        // 롤백 (트랜잭션 drop 시 자동)
        return Outcome::Fault("Insufficient credits or user not found".to_string());
    }

    // 2. 입금
    try_outcome!(
        sqlx::query("UPDATE users SET credits = credits + $1 WHERE id = $2")
            .bind(input.amount)
            .bind(input.to_user_id)
            .execute(&mut *tx)
            .await
    );

    // 3. 트랜잭션 로그
    try_outcome!(
        sqlx::query("INSERT INTO transactions (from_user_id, to_user_id, amount) VALUES ($1, $2, $3)")
            .bind(input.from_user_id)
            .bind(input.to_user_id)
            .bind(input.amount)
            .execute(&mut *tx)
            .await
    );

    // 커밋
    try_outcome!(tx.commit().await, "Failed to commit transaction");

    Outcome::Next(serde_json::json!({
        "success": true,
        "from_user_id": input.from_user_id,
        "to_user_id": input.to_user_id,
        "amount": input.amount
    }))
}
}

// docs/03_guides/cookbook/database.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use sqlx::PgPool;
#[transition]
async fn complex_operation(
    input: (),
    _res: &(),
    bus: &mut ranvier_core::Bus,
) -> Outcome<String, String> {
    let pool = bus.get_cloned::<PgPool>().expect("DB pool");
    let mut tx = try_outcome!(pool.begin().await);

    // 메인 작업
    try_outcome!(
        sqlx::query("INSERT INTO logs (message) VALUES ($1)")
            .bind("Start")
            .execute(&mut *tx)
            .await
    );

    // Savepoint 생성
    try_outcome!(sqlx::query("SAVEPOINT my_savepoint").execute(&mut *tx).await);

    // 위험한 작업 시도
    let risky_result = sqlx::query("INSERT INTO risky_table (data) VALUES ($1)")
        .bind("test")
        .execute(&mut *tx)
        .await;

    if risky_result.is_err() {
        // Savepoint로 롤백
        try_outcome!(
            sqlx::query("ROLLBACK TO SAVEPOINT my_savepoint")
                .execute(&mut *tx)
                .await
        );

        try_outcome!(
            sqlx::query("INSERT INTO logs (message) VALUES ($1)")
                .bind("Risky operation failed")
                .execute(&mut *tx)
                .await
        );
    }

    // 전체 커밋
    try_outcome!(tx.commit().await);

    Outcome::Next("Operation completed with partial rollback".to_string())
}
}

// docs/03_guides/cookbook/database.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
mod post {
    use sea_orm::entity::prelude::*;
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "posts")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub user_id: i32,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {
        #[sea_orm(belongs_to = "super::user::Entity", from = "Column::UserId", to = "super::user::Column::Id")]
        User,
    }
    impl Related<super::user::Entity> for Entity {
        fn to() -> RelationDef {
            Relation::User.def()
        }
    }
    impl ActiveModelBehavior for ActiveModel {}
}
mod user {
use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize, serde::Deserialize)]
#[sea_orm(table_name = "users")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i32,
    pub name: String,
    pub email: String,
    #[sea_orm(column_type = "Timestamp")]
    pub created_at: chrono::NaiveDateTime,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(has_many = "super::post::Entity")]
    Posts,
}

impl Related<super::post::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Posts.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
}
}

// docs/03_guides/cookbook/database.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(Users::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Users::Id)
                            .integer()
                            .not_null()
                            .auto_increment()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(Users::Name).string().not_null())
                    .col(ColumnDef::new(Users::Email).string().not_null().unique_key())
                    .col(
                        ColumnDef::new(Users::CreatedAt)
                            .timestamp()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(Users::Table).to_owned())
            .await
    }
}

#[derive(DeriveIden)]
enum Users {
    Table,
    Id,
    Name,
    Email,
    CreatedAt,
}
}

// docs/03_guides/cookbook/database.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use sea_orm::{Database, DatabaseConnection, EntityTrait, Set, ActiveModelTrait};

mod entities {
    pub mod user {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
        #[sea_orm(table_name = "users")]
        pub struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            pub name: String,
            pub email: String,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}
    }
}

use entities::user;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let database_url = std::env::var("DATABASE_URL")?;
    let db: DatabaseConnection = Database::connect(&database_url).await?;

    let db_clone = db.clone();

    Ranvier::http()
        .bind("127.0.0.1:3000")
        .bus_injector(move |_parts, bus| {
            bus.insert(db_clone.clone());
        })
        .get("/api/users", Axon::simple::<String>("list").then(list_users_orm))
        .post_typed("/api/users", Axon::typed::<CreateUserInput, String>("create").then(create_user_orm))
        .run(())
        .await?;

    Ok(())
}

#[transition]
async fn list_users_orm(
    _input: (),
    _res: &(),
    bus: &mut ranvier_core::Bus,
) -> Outcome<serde_json::Value, String> {
    let db = bus.get_cloned::<DatabaseConnection>().expect("DB connection");

    let users: Vec<user::Model> = try_outcome!(user::Entity::find().all(&db).await);

    Outcome::Next(serde_json::json!({ "users": users }))
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
struct CreateUserInput {
    name: String,
    email: String,
}

#[transition]
async fn create_user_orm(
    input: CreateUserInput,
    _res: &(),
    bus: &mut ranvier_core::Bus,
) -> Outcome<serde_json::Value, String> {
    let db = bus.get_cloned::<DatabaseConnection>().expect("DB connection");

    let new_user = user::ActiveModel {
        name: Set(input.name.clone()),
        email: Set(input.email.clone()),
        ..Default::default()
    };

    let result = try_outcome!(new_user.insert(&db).await);

    Outcome::Next(serde_json::json!({
        "id": result.id,
        "name": result.name,
        "email": result.email
    }))
}
}

// docs/03_guides/cookbook/database.md block 09
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use sqlx::{Pool, Sqlite, Postgres};

#[derive(Clone)]
enum DbPool {
    Sqlite(Pool<Sqlite>),
    Postgres(Pool<Postgres>),
}

async fn create_pool() -> Result<DbPool, Box<dyn std::error::Error>> {
    let env = std::env::var("ENV").unwrap_or_else(|_| "development".to_string());

    match env.as_str() {
        "production" => {
            let database_url = std::env::var("DATABASE_URL")?;
            let pool = sqlx::postgres::PgPoolOptions::new()
                .max_connections(10)
                .connect(&database_url)
                .await?;
            Ok(DbPool::Postgres(pool))
        }
        _ => {
            let pool = sqlx::sqlite::SqlitePoolOptions::new()
                .max_connections(5)
                .connect("sqlite:./data.db")
                .await?;
            Ok(DbPool::Sqlite(pool))
        }
    }
}

impl DbPool {
    async fn execute(&self, query: &str) -> Result<(), sqlx::Error> {
        match self {
            DbPool::Sqlite(pool) => {
                sqlx::query(query).execute(pool).await?;
            }
            DbPool::Postgres(pool) => {
                sqlx::query(query).execute(pool).await?;
            }
        }
        Ok(())
    }
}
}

// docs/03_guides/cookbook/database.md block 11
#[rustfmt::skip]
mod b11 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use sqlx::PgPool;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, sqlx::FromRow)]
struct User {
    id: i32,
    name: String,
    email: String,
    created_at: chrono::NaiveDateTime,
}

#[derive(Serialize, Deserialize, schemars::JsonSchema)]
struct CreateUserInput {
    name: String,
    email: String,
}

#[derive(Serialize, Deserialize, schemars::JsonSchema)]
struct UpdateUserInput {
    name: Option<String>,
    email: Option<String>,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // 환경 변수 로드
    let database_url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgresql://postgres:password@localhost/ranvier_demo".to_string());

    // Pool 생성
    let pool = PgPool::connect(&database_url).await?;

    // 테이블 생성 (migration 대용)
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS users (
            id SERIAL PRIMARY KEY,
            name VARCHAR(255) NOT NULL,
            email VARCHAR(255) NOT NULL UNIQUE,
            created_at TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP
        )
        "#,
    )
    .execute(&pool)
    .await?;

    println!("Database initialized");

    let db = pool.clone();

    // HTTP 서버 시작
    Ranvier::http()
        .bind("127.0.0.1:3000")
        .bus_injector(move |_parts, bus| {
            bus.insert(db.clone());
        })
        .get("/api/users", Axon::simple::<String>("list_users").then(list_users))
        .get("/api/users/:id", Axon::simple::<String>("get_user").then(get_user))
        .post_typed("/api/users", Axon::typed::<CreateUserInput, String>("create_user").then(create_user))
        .put_typed("/api/users/:id", Axon::typed::<UpdateUserInput, String>("update_user").then(update_user))
        .delete("/api/users/:id", Axon::simple::<String>("delete_user").then(delete_user))
        .run(())
        .await?;

    Ok(())
}

#[transition]
async fn list_users(
    _input: (),
    _res: &(),
    bus: &mut ranvier_core::Bus,
) -> Outcome<serde_json::Value, String> {
    let pool = bus.get_cloned::<PgPool>().expect("DB pool");

    let users = try_outcome!(
        sqlx::query_as::<_, User>("SELECT id, name, email, created_at FROM users ORDER BY id")
            .fetch_all(&pool)
            .await,
        "Database error"
    );

    Outcome::Next(serde_json::json!({ "users": users }))
}

#[transition]
async fn get_user(
    _input: (),
    _res: &(),
    bus: &mut ranvier_core::Bus,
) -> Outcome<serde_json::Value, String> {
    let pool = bus.get_cloned::<PgPool>().expect("DB pool");
    let id: i32 = try_outcome!(bus.path_param("id"));

    let user = try_outcome!(
        sqlx::query_as::<_, User>("SELECT id, name, email, created_at FROM users WHERE id = $1")
            .bind(id)
            .fetch_optional(&pool)
            .await,
        "Database error"
    );

    match user {
        Some(u) => Outcome::Next(serde_json::to_value(u).unwrap()),
        None => Outcome::Fault("User not found".to_string()),
    }
}

#[transition]
async fn create_user(
    input: CreateUserInput,
    _res: &(),
    bus: &mut ranvier_core::Bus,
) -> Outcome<serde_json::Value, String> {
    let pool = bus.get_cloned::<PgPool>().expect("DB pool");

    let user = try_outcome!(
        sqlx::query_as::<_, User>(
            "INSERT INTO users (name, email) VALUES ($1, $2)
             RETURNING id, name, email, created_at"
        )
        .bind(&input.name)
        .bind(&input.email)
        .fetch_one(&pool)
        .await,
        "Database error"
    );

    Outcome::Next(serde_json::to_value(user).unwrap())
}

#[transition]
async fn update_user(
    input: UpdateUserInput,
    _res: &(),
    bus: &mut ranvier_core::Bus,
) -> Outcome<serde_json::Value, String> {
    let pool = bus.get_cloned::<PgPool>().expect("DB pool");
    let id: i32 = try_outcome!(bus.path_param("id"));

    // 동적 쿼리 빌드
    let mut query = String::from("UPDATE users SET ");
    let mut updates = Vec::new();
    let mut bind_count = 1;

    if let Some(name) = &input.name {
        updates.push(format!("name = ${}", bind_count));
        bind_count += 1;
    }
    if let Some(email) = &input.email {
        updates.push(format!("email = ${}", bind_count));
        bind_count += 1;
    }

    if updates.is_empty() {
        return Outcome::Fault("No fields to update".to_string());
    }

    query.push_str(&updates.join(", "));
    query.push_str(&format!(" WHERE id = ${} RETURNING id, name, email, created_at", bind_count));

    let mut query_builder = sqlx::query_as::<_, User>(&query);
    if let Some(name) = input.name {
        query_builder = query_builder.bind(name);
    }
    if let Some(email) = input.email {
        query_builder = query_builder.bind(email);
    }
    query_builder = query_builder.bind(id);

    let user = try_outcome!(query_builder.fetch_optional(&pool).await, "Database error");

    match user {
        Some(u) => Outcome::Next(serde_json::to_value(u).unwrap()),
        None => Outcome::Fault("User not found".to_string()),
    }
}

#[transition]
async fn delete_user(
    _input: (),
    _res: &(),
    bus: &mut ranvier_core::Bus,
) -> Outcome<serde_json::Value, String> {
    let pool = bus.get_cloned::<PgPool>().expect("DB pool");
    let id: i32 = try_outcome!(bus.path_param("id"));

    let result = try_outcome!(
        sqlx::query("DELETE FROM users WHERE id = $1")
            .bind(id)
            .execute(&pool)
            .await,
        "Database error"
    );

    if result.rows_affected() == 0 {
        Outcome::Fault("User not found".to_string())
    } else {
        Outcome::Next(serde_json::json!({ "success": true }))
    }
}
}

// docs/03_guides/cookbook/database.md block 12
#[rustfmt::skip]
mod b12 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use sqlx::PgPool;
#[derive(Debug, serde::Serialize, serde::Deserialize, sqlx::FromRow)]
struct User { id: i32, name: String, email: String, created_at: chrono::NaiveDateTime }
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
struct ListQuery {
    page: Option<i64>,
    per_page: Option<i64>,
    search: Option<String>,
}

#[derive(Serialize)]
struct PaginatedResponse<T> {
    data: Vec<T>,
    page: i64,
    per_page: i64,
    total: i64,
    total_pages: i64,
}

#[transition]
async fn list_users_paginated(
    query: ListQuery,
    _res: &(),
    bus: &mut ranvier_core::Bus,
) -> Outcome<serde_json::Value, String> {
    let pool = bus.get_cloned::<PgPool>().expect("DB pool");

    let page = query.page.unwrap_or(1).max(1);
    let per_page = query.per_page.unwrap_or(10).clamp(1, 100);
    let offset = (page - 1) * per_page;

    // 전체 카운트
    let count_query = if let Some(search) = &query.search {
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM users WHERE name ILIKE $1 OR email ILIKE $1"
        )
        .bind(format!("%{}%", search))
    } else {
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM users")
    };

    let total = try_outcome!(count_query.fetch_one(&pool).await);

    // 데이터 조회
    let users_query = if let Some(search) = &query.search {
        sqlx::query_as::<_, User>(
            "SELECT id, name, email, created_at FROM users
             WHERE name ILIKE $1 OR email ILIKE $1
             ORDER BY id LIMIT $2 OFFSET $3"
        )
        .bind(format!("%{}%", search))
        .bind(per_page)
        .bind(offset)
    } else {
        sqlx::query_as::<_, User>(
            "SELECT id, name, email, created_at FROM users
             ORDER BY id LIMIT $1 OFFSET $2"
        )
        .bind(per_page)
        .bind(offset)
    };

    let users = try_outcome!(users_query.fetch_all(&pool).await);

    let response = PaginatedResponse {
        data: users,
        page,
        per_page,
        total,
        total_pages: (total + per_page - 1) / per_page,
    };

    Outcome::Next(serde_json::to_value(response).unwrap())
}
}

// docs/03_guides/cookbook/database.md block 13
#[rustfmt::skip]
mod b13 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use sqlx::PgPool;
#[transition]
async fn pool_stats(
    _input: (),
    _res: &(),
    bus: &mut ranvier_core::Bus,
) -> Outcome<serde_json::Value, String> {
    let pool = bus.get_cloned::<PgPool>().expect("DB pool");

    Outcome::Next(serde_json::json!({
        "size": pool.size(),
        "idle": pool.num_idle(),
        "max_connections": pool.options().get_max_connections(),
    }))
}
}

// docs/03_guides/cookbook/database.md block 15
#[rustfmt::skip]
mod b15 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use sqlx::PgPool;
#[derive(Debug, serde::Serialize, serde::Deserialize, sqlx::FromRow)]
struct User { id: i32, name: String, email: String, created_at: chrono::NaiveDateTime }
use thiserror::Error;

#[derive(Debug, Error)]
enum AppError {
    #[error("Database error: {0}")]
    Database(#[from] sqlx::Error),

    #[error("User not found: {0}")]
    NotFound(i32),

    #[error("Validation error: {0}")]
    Validation(String),
}

impl From<AppError> for String {
    fn from(err: AppError) -> String {
        err.to_string()
    }
}

#[transition]
async fn safe_get_user(
    _input: (),
    _res: &(),
    bus: &mut ranvier_core::Bus,
) -> Outcome<serde_json::Value, String> {
    match get_user_internal(bus).await {
        Ok(user) => Outcome::Next(serde_json::to_value(user).unwrap()),
        Err(e) => Outcome::Fault(e.into()),
    }
}

async fn get_user_internal(bus: &ranvier_core::Bus) -> Result<User, AppError> {
    let pool = bus.get_cloned::<PgPool>()
        .map_err(|_| AppError::Validation("DB pool not found".to_string()))?;

    let id: i32 = bus.path_param("id").map_err(AppError::Validation)?;

    let user = sqlx::query_as::<_, User>("SELECT * FROM users WHERE id = $1")
        .bind(id)
        .fetch_optional(&pool)
        .await?
        .ok_or_else(|| AppError::NotFound(id))?;

    Ok(user)
}
}

// docs/03_guides/cookbook/database.md block 16
#[rustfmt::skip]
mod b16 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use sqlx::postgres::PgPoolOptions;
fn _example() -> PgPoolOptions {
let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
PgPoolOptions::new()
    .max_connections((cores * 2) as u32)
}
}

// docs/03_guides/cookbook/database.md block 17
#[rustfmt::skip]
mod b17 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
struct NewUser { name: String, email: String }
async fn _example(pool: sqlx::PgPool, users: Vec<NewUser>) -> Result<(), sqlx::Error> {
let mut tx = pool.begin().await?;
for user in users {
    sqlx::query("INSERT INTO users (name, email) VALUES ($1, $2)")
        .bind(user.name)
        .bind(user.email)
        .execute(&mut *tx)
        .await?;
}
tx.commit().await?;
Ok(())
}
}

// docs/03_guides/cookbook/database.md block 18
#[rustfmt::skip]
mod b18 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use sqlx::postgres::{PgPool, PgPoolOptions};
use std::time::Duration;
async fn _example(database_url: String) -> Result<PgPool, sqlx::Error> {
Ok(
PgPoolOptions::new()
    .acquire_timeout(Duration::from_secs(3))
    .connect(&database_url)
    .await?
)
}
}
