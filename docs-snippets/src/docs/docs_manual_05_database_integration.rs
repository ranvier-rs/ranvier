// Generated from docs/manual/05_DATABASE_INTEGRATION.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/manual/05_DATABASE_INTEGRATION.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use sqlx::{postgres::PgPoolOptions, PgPool};
use std::time::Duration;

#[derive(Clone)]
struct DbPool(PgPool);

async fn init_pool(database_url: &str) -> anyhow::Result<DbPool> {
    let pool = PgPoolOptions::new()
        .max_connections(32)
        .min_connections(4)
        .acquire_timeout(Duration::from_secs(5))
        .connect(database_url)
        .await?;

    Ok(DbPool(pool))
}
}

// docs/manual/05_DATABASE_INTEGRATION.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(serde::Serialize, serde::Deserialize, sqlx::FromRow)]
struct User {
    id: i64,
    name: String,
    email: String,
}
use ranvier_core::prelude::*;
use ranvier_macros::transition;
use sqlx::PgPool;

#[transition]
async fn list_users(_: (), _: &(), bus: &mut Bus) -> Outcome<Vec<User>, String> {
    let pool = try_outcome!(bus.get_cloned::<PgPool>(), "PgPool");

    let rows = Outcome::from_result_ctx(
        sqlx::query_as::<_, User>("SELECT id, name, email FROM users ORDER BY id")
            .fetch_all(&pool)
            .await,
        "users query failed",
    );

    rows
}
}

// docs/manual/05_DATABASE_INTEGRATION.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
mod safe_query_builder {
    pub enum SqlValue {
        Int(i64),
        Float(f64),
        Text(String),
        Bool(bool),
        Null,
    }
    pub enum SortDirection {
        Asc,
        Desc,
    }
    pub struct BuiltQuery {
        pub sql: String,
        pub bindings: Vec<SqlValue>,
    }
    pub struct QueryBuilder;
    impl QueryBuilder {
        pub fn new(_base_sql: &str) -> Self {
            QueryBuilder
        }
        pub fn filter_optional(self, _column: &str, _value: &Option<impl Into<String> + Clone>) -> Self {
            self
        }
        pub fn filter_like(self, _column: &str, _pattern: &str) -> Self {
            self
        }
        pub fn order_by(self, _column: &str, _direction: SortDirection) -> Self {
            self
        }
        pub fn paginate(self, _limit: i64, _offset: i64) -> Self {
            self
        }
        pub fn build(self) -> BuiltQuery {
            todo!()
        }
    }
}
#[derive(sqlx::FromRow)]
struct User {
    id: i64,
    name: String,
}
struct Search {
    status: Option<String>,
}
struct Page {
    per_page: i64,
}
impl Page {
    fn offset(&self) -> i64 {
        0
    }
}
fn _example(search: Search, page: Page) {
    use self::safe_query_builder::{QueryBuilder, SortDirection, SqlValue};
// in the application: use crate::safe_query_builder::{QueryBuilder, SortDirection, SqlValue};

let query = QueryBuilder::new("SELECT * FROM users")
    .filter_optional("status", &search.status)
    .filter_like("name", "%alice%")
    .order_by("created_at", SortDirection::Desc)
    .paginate(page.per_page, page.offset())
    .build();

let mut statement = sqlx::query_as::<sqlx::Postgres, User>(&query.sql);
for binding in query.bindings {
    statement = match binding {
        SqlValue::Int(v) => statement.bind(v),
        SqlValue::Float(v) => statement.bind(v),
        SqlValue::Text(v) => statement.bind(v),
        SqlValue::Bool(v) => statement.bind(v),
        SqlValue::Null => statement.bind(Option::<String>::None),
    };
}
}
}

// docs/manual/05_DATABASE_INTEGRATION.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use http::StatusCode;
use ranvier_http::{HttpResponse, IntoResponse};

fn map_db_error(error: &sqlx::Error) -> HttpResponse {
    match error {
        sqlx::Error::RowNotFound => {
            (StatusCode::NOT_FOUND, "record not found").into_response()
        }
        other => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("database error: {other}"),
        )
            .into_response(),
    }
}
}
