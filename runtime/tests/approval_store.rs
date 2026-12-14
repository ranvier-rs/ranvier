//! Shared approval stores (PostgreSQL, Redis) meet the Inspector's approval
//! store contract, and two Inspector instances racing to approve the same
//! request apply it once. Run with `--ignored` against disposable instances
//! named by `RANVIER_PERSISTENCE_POSTGRES_URL` and
//! `RANVIER_PERSISTENCE_REDIS_URL`.

#![cfg(all(
    feature = "inspector",
    any(feature = "persistence-postgres", feature = "persistence-redis")
))]

use ranvier_inspector::ActionRequest;
use ranvier_inspector::approval::{
    ApprovalError, ApprovalStore, PendingApproval, approval_store_contract,
};
use std::sync::Arc;
use std::time::Duration;

async fn race(store_a: Arc<dyn ApprovalStore>, store_b: Arc<dyn ApprovalStore>) {
    let mut request = ActionRequest::new(serde_json::json!({"action": "complete"}), 7);
    request.operator = Some("alice".into());
    let now = 2_000_000;
    let item = PendingApproval::new(
        "race",
        &request,
        serde_json::Value::Null,
        now,
        Duration::from_secs(60),
    );
    store_a.insert(item.clone(), now).await.unwrap();
    let (a, b) = tokio::join!(
        store_a.take(&item.id, "bob", &item.hash, now + 1),
        store_b.take(&item.id, "carol", &item.hash, now + 1)
    );
    let won = [a.is_ok(), b.is_ok()].iter().filter(|ok| **ok).count();
    assert_eq!(won, 1, "exactly one instance approves: {a:?} {b:?}");
    for result in [a, b] {
        if let Err(error) = result {
            assert_eq!(error, ApprovalError::NotFound);
        }
    }
}

#[cfg(feature = "persistence-postgres")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires an isolated PostgreSQL fixture URL"]
async fn postgres_approval_store_contract_and_race() {
    use ranvier_runtime::PostgresApprovalStore;
    let url = std::env::var("RANVIER_PERSISTENCE_POSTGRES_URL")
        .expect("explicit isolated PostgreSQL fixture URL required");
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(8)
        .connect(&url)
        .await
        .unwrap();
    let prefix = format!("rap_{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
    let store = PostgresApprovalStore::with_table_prefix(pool.clone(), &prefix).unwrap();
    store.ensure_schema().await.unwrap();
    store.ensure_schema().await.unwrap();
    approval_store_contract(&store).await;
    // Two Inspector instances, each with its own store value on the same table.
    let other = PostgresApprovalStore::with_table_prefix(pool, &prefix).unwrap();
    race(Arc::new(store), Arc::new(other)).await;
    assert!(
        PostgresApprovalStore::with_table_prefix(
            sqlx::postgres::PgPoolOptions::new()
                .connect_lazy(&url)
                .unwrap(),
            "Bad;Prefix"
        )
        .is_err()
    );
}

#[cfg(feature = "persistence-redis")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires an isolated Redis fixture URL"]
async fn redis_approval_store_contract_and_race() {
    use ranvier_runtime::RedisApprovalStore;
    let url = std::env::var("RANVIER_PERSISTENCE_REDIS_URL")
        .expect("explicit isolated Redis fixture URL required");
    let prefix = format!("rap:{}", uuid::Uuid::new_v4().simple());
    let manager = |url: String| async move {
        redis::aio::ConnectionManager::new(redis::Client::open(url.as_str()).unwrap())
            .await
            .unwrap()
    };
    let store = RedisApprovalStore::with_prefix(manager(url.clone()).await, prefix.clone());
    approval_store_contract(&store).await;
    let other = RedisApprovalStore::with_prefix(manager(url.clone()).await, prefix);
    race(Arc::new(store), Arc::new(other)).await;
}
