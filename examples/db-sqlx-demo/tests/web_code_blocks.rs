// Generated from public web strings by web/scripts/extract-code-blocks-fixture.mjs. Do not edit.
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod manual_persistence {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_runtime::persistence::{PersistenceHandle, PostgresPersistenceStore};
async fn setup(pool: sqlx::Pool<sqlx::Postgres>, bus: &mut Bus) -> anyhow::Result<()> {
// Cargo.toml: feature persistence-postgres
let store = PostgresPersistenceStore::new(pool);
store.ensure_schema().await?;
bus.insert(PersistenceHandle::from_store(store));
Ok(())
}
}
