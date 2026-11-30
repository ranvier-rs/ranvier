// Generated from docs/03_guides/distributed_execution_guide.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/distributed_execution_guide.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::DistributedLock;
async fn process_singleton_job(lock: &impl DistributedLock) {
    if lock.try_acquire("job:daily_cleanup", 60000).await.unwrap() {
        println!("Cleanup job acquired and running...");
        // 작업 수행
        // 완료 후 락 해제 (또는 TTL 만료 대기)
        lock.release("job:daily_cleanup").await.unwrap();
    }
}
}

// docs/03_guides/distributed_execution_guide.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::ClusterBus;
async fn broadcast_state_change(bus: &impl ClusterBus) {
    let payload = b"update_cache:user_123";
    bus.publish("ranvier:events", payload).await.unwrap();
}
}
