//! One call of the code of a step.

use super::Shared;
use crate::flow::{Given, Ready};
use crate::json::Json;
use crate::machine::decide::Answered;
use crate::machine::record::Cause;
use crate::step::Cx;
use crate::store::{Store, Work};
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

/// What became of an attempt.
pub(super) enum Word {
    Answer(Answered),
    /// A round is done, and the next one goes on from here.
    More(Json),
    /// The connection was lost with the transaction in it.
    Lost,
    /// The step ended its transaction itself.
    Escaped,
}

impl Word {
    pub(super) fn word(&self) -> &'static str {
        match self {
            Self::Answer(answered) => answered.word(),
            Self::More(_) => "completed",
            Self::Lost | Self::Escaped => "unknown",
        }
    }
}

pub(super) struct Said<S: Store> {
    pub(super) key: Key,
    pub(super) word: Word,
    /// The transaction with the effect of the step. It is committed with the
    /// record of the answer, or not at all.
    pub(super) work: Option<S::Hold>,
}

impl<S: Store> Said<S> {
    pub(super) fn only(key: Key, answered: Answered) -> Self {
        Self {
            key,
            word: Word::Answer(answered),
            work: None,
        }
    }
}

tokio::task_local! {
    static IN_A_STEP: ();
}

/// Whether the code of a step is what calls. Tasks that it has spawned are not
/// known.
pub(crate) fn is_in_a_step() -> bool {
    IN_A_STEP.try_with(|()| ()).is_ok()
}

/// Runs a step. `needs_sql` is whether it gets a transaction.
pub(super) async fn attempt<S: Store, A: Send + Sync + 'static>(
    shared: &Shared<S, A>,
    key: Key,
    ready: Ready<A>,
    cx: Cx<A>,
    limit: Duration,
    needs_sql: bool,
) -> Said<S> {
    let limit_of_values = shared.store.value_limit();
    if !needs_sql {
        let given = run(ready, cx, None, limit, limit_of_values).await;
        let Given::Answer(answered) = given else {
            unreachable!("only a transaction has rounds")
        };
        return Said::only(key, answered);
    }
    let lend = || shared.store.lend(limit);
    let (work, lent) = tokio::select! {
        lent = shared.until_it_answers(lend) => lent,
        _ = cx.stop_requested() => return Said::only(key, Answered::Stopped),
    };
    let given = run(ready, cx, Some(work), limit, limit_of_values).await;
    let back = match given {
        // What the step left on the connection goes with it.
        Given::Answer(Answered::Accident(..)) => Err(lent),
        _ => shared.store.back(lent),
    };
    let (answered, rolled_back) = match (given, back) {
        (Given::Answer(Answered::Ok(value)), Ok(work)) => {
            let word = Word::Answer(Answered::Ok(value));
            let work = Some(work);
            return Said { key, word, work };
        }
        (Given::More(position), Ok(work)) => {
            let word = Word::More(position);
            let work = Some(work);
            return Said { key, word, work };
        }
        (Given::Answer(answered), Ok(work)) => (answered, shared.store.roll_back(work).await),
        (Given::Answer(Answered::Ok(_)) | Given::More(_), Err(lent)) => {
            let reason = "it kept its transaction".to_owned();
            let answered = Answered::Accident(Cause::Fault, reason);
            (answered, shared.store.cut_off(lent).await)
        }
        (Given::Answer(answered), Err(lent)) => (answered, shared.store.cut_off(lent).await),
    };
    let word = match (rolled_back, answered) {
        (Ok(false), _) => Word::Escaped,
        // The step saw the errors of a lost connection, which say nothing about
        // the step.
        (Err(_), Answered::Temporary(_) | Answered::Later(..)) => Word::Lost,
        (_, answered) => Word::Answer(answered),
    };
    let work = None;
    Said { key, word, work }
}

/// Runs the code of a step. A panic, the time limit and a result that is too
/// large are accidents. What the panic said stays out of the journal: it may
/// contain anything.
async fn run<A>(
    ready: Ready<A>,
    cx: Cx<A>,
    work: Option<Work>,
    limit: Duration,
    limit_of_values: usize,
) -> Given {
    let accident = |cause, why: &str| Given::Answer(Answered::Accident(cause, why.to_owned()));
    let outflow = cx.of_attempt().outflow.clone();
    let step = IN_A_STEP.scope((), caught(async move { ready(cx, work).await }));
    let done = match outflow {
        Some(outflow) => outflow.within(step).await,
        None => tokio::time::timeout(limit, step)
            .await
            .map_err(|_| Cause::Timeout),
    };
    match done {
        Err(Cause::Idle) => accident(Cause::Idle, "its next item took too long"),
        Err(cause) => accident(cause, "it ran out of time"),
        Ok(None) => accident(Cause::Fault, "it panicked"),
        Ok(Some(Given::Answer(Answered::Ok(value)) | Given::More(value)))
            if value.text().len() > limit_of_values =>
        {
            accident(Cause::Fault, "its result is too large for the journal")
        }
        Ok(Some(given)) => given,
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
