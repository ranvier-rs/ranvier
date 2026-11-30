// Generated from docs/03_guides/cookbook_db_migration.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook_db_migration.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use sqlx::PgPool;
async fn connect_with_retry(url: &str, max_attempts: u32) -> PgPool {
    for attempt in 1..=max_attempts {
        match PgPool::connect(url).await {
            Ok(pool) => return pool,
            Err(e) => {
                tracing::warn!("DB connection attempt {}/{}: {}", attempt, max_attempts, e);
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            }
        }
    }
    panic!("Failed to connect to database after {} attempts", max_attempts);
}
}
