// Generated from docs/manual/08_GRAPHQL.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/manual/08_GRAPHQL.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_graphql::{Object, Schema, EmptySubscription, Context};
use ranvier_core::prelude::*;
use ranvier_runtime::{Axon, ExecutionReport};
use std::sync::Arc;

pub type MyWorkflow = Axon<(), String, String, ()>;

struct MutationRoot;

#[Object]
impl MutationRoot {
    async fn start_process(&self, ctx: &Context<'_>) -> async_graphql::Result<String> {
        let axon = ctx.data::<Arc<MyWorkflow>>()?;
        let mut bus = Bus::new();
        
        match axon.execute((), &(), &mut bus).await {
            ExecutionReport::Unpersisted { result: Outcome::Next(val), .. } => Ok(val),
            ExecutionReport::Unpersisted { result: Outcome::Fault(err), .. } => {
                Err(async_graphql::Error::new(err))
            }
            _ => Err(async_graphql::Error::new("Unexpected termination")),
        }
    }
}
}
