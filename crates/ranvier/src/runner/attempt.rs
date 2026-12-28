//! One call of the code of a step.

use crate::flow::Ready;
use crate::machine::decide::Answered;
use crate::machine::record::Cause;
use crate::step::Cx;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::pin;
use std::task::Poll;
use std::time::Duration;

/// One attempt of a step or of its undo.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Key {
    pub(super) step: String,
    pub(super) undo: bool,
    pub(super) attempt: u32,
}

/// Runs a step. A panic, the time limit and a result that is too large are
/// accidents. What the panic said stays out of the journal: it may contain
/// anything.
pub(super) async fn attempt<A>(
    ready: Ready<A>,
    cx: Cx<A>,
    limit: Duration,
    value_limit: usize,
) -> Answered {
    let accident = |cause, why: &str| Answered::Accident(cause, why.to_owned());
    match tokio::time::timeout(limit, caught(async move { ready(cx).await })).await {
        Err(_) => accident(Cause::Timeout, "it ran out of time"),
        Ok(None) => accident(Cause::Fault, "it panicked"),
        Ok(Some(Answered::Ok(value))) if value.text().len() > value_limit => {
            accident(Cause::Fault, "its result is too large for the journal")
        }
        Ok(Some(answered)) => answered,
    }
}

/// The result of a future, or nothing if it panics.
async fn caught<T>(future: impl Future<Output = T>) -> Option<T> {
    let mut future = pin!(future);
    std::future::poll_fn(move |cx| {
        match catch_unwind(AssertUnwindSafe(|| future.as_mut().poll(cx))) {
            Ok(Poll::Pending) => Poll::Pending,
            Ok(Poll::Ready(value)) => Poll::Ready(Some(value)),
            Err(_) => Poll::Ready(None),
        }
    })
    .await
}
