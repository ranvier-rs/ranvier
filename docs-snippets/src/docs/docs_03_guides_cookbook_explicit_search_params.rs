// Generated from docs/03_guides/cookbook_explicit_search_params.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook_explicit_search_params.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use sqlx::PgPool;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, sqlx::FromRow)]
pub struct Item { pub id: i64, pub name: String }
use ranvier::prelude::*;

#[transition]
async fn list_items(_: (), _: &(), bus: &mut Bus) -> Outcome<Paginated<Item>, String> {
    let page = PageParams::from_bus(bus);
    // page.page = 1 (default), page.per_page = 20 (default)
    // With ?page=3&per_page=50 → page.page = 3, page.per_page = 50

    let pool = try_outcome!(bus.get_cloned::<PgPool>(), "PgPool");
    let total: i64 = try_outcome!(
        sqlx::query_scalar("SELECT COUNT(*) FROM items")
            .fetch_one(&pool).await, "count"
    );
    let items: Vec<Item> = try_outcome!(
        sqlx::query_as("SELECT * FROM items ORDER BY id LIMIT $1 OFFSET $2")
            .bind(page.per_page)
            .bind(page.offset())
            .fetch_all(&pool).await, "query"
    );
    Outcome::Next(Paginated::new(items, total, &page))
}
}

// docs/03_guides/cookbook_explicit_search_params.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_http::prelude::*;

struct InterfaceSearch {
    page: PageParams,
    intf_id: Option<String>,
    intf_nm: Option<String>,
    status: Option<String>,
    use_yn: Option<String>,
}

impl InterfaceSearch {
    fn from_bus(bus: &Bus) -> Self {
        Self {
            page: PageParams::from_bus(bus),
            intf_id: bus.query_param("intf_id"),
            intf_nm: bus.query_param("intf_nm"),
            status: bus.query_param("status"),
            use_yn: bus.query_param("use_yn"),
        }
    }
}
}

// docs/03_guides/cookbook_explicit_search_params.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use sqlx::PgPool;
mod safe_query_builder {
    pub struct BuiltQuery { pub sql: String }
    pub struct QueryBuilder;
    impl QueryBuilder {
        pub fn new(_base_sql: &str) -> Self { QueryBuilder }
        pub fn filter_optional(self, _column: &str, _value: &Option<String>) -> Self { self }
        pub fn paginate(self, _limit: i64, _offset: i64) -> Self { self }
        pub fn build(self) -> BuiltQuery { todo!() }
    }
}
use safe_query_builder::BuiltQuery;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct InterfaceInfo { pub intf_id: String }
struct InterfaceSearch { page: PageParams, intf_id: Option<String>, intf_nm: Option<String>, status: Option<String>, use_yn: Option<String> }
impl InterfaceSearch { fn from_bus(_bus: &Bus) -> Self { todo!() } }
async fn fetch_page(_pool: &PgPool, _query: &BuiltQuery) -> Result<(Vec<InterfaceInfo>, i64), sqlx::Error> { todo!() }
use safe_query_builder::QueryBuilder;

#[transition]
async fn search_interfaces(_: (), _: &(), bus: &mut Bus) -> Outcome<Paginated<InterfaceInfo>, String> {
    let search = InterfaceSearch::from_bus(bus);
    let pool = try_outcome!(bus.get_cloned::<PgPool>(), "PgPool");

    // Copy the helper from db-sqlx-demo/src/safe_query_builder.rs
    let query = QueryBuilder::new("SELECT * FROM tb_intf_inf")
        .filter_optional("intf_id", &search.intf_id)
        .filter_optional("intf_nm", &search.intf_nm)
        .filter_optional("use_yn", &search.use_yn)
        .paginate(search.page.per_page, search.page.offset())
        .build();

    // Bind query.bindings, fetch the page and the total count, then return
    let (items, total) = try_outcome!(fetch_page(&pool, &query).await, "query");
    Outcome::Next(Paginated::new(items, total, &search.page))
}
}
