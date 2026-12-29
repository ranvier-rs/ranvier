//! Items on the way from the step that makes them to whoever takes them.
//!
//! They are not in the journal. What is there is that the step ran, how far it
//! said it had come, and how it ended.

use crate::client::{Client, Outcome};
use crate::flow::answered;
use crate::json::Json;
use crate::machine::decide::Answered;
use crate::machine::record::Cause;
use crate::step::{Data, Failure, Stop};
use crate::store::{Store, StoreError};
use futures_core::Stream;
use std::any::Any;
use std::fmt;
use std::marker::PhantomData;
use std::pin::{Pin, pin};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, ready};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;

/// Nobody takes the items any more, or the execution was cancelled. With `?` in
/// a step this becomes [`Failure::Interrupted`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Disconnected;

impl fmt::Display for Disconnected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("nobody takes the items any more")
    }
}

impl std::error::Error for Disconnected {}

impl From<Disconnected> for Failure {
    fn from(_: Disconnected) -> Self {
        Self::Interrupted
    }
}

/// The runner's end of a stream whose consumer is in this process. When it is
/// dropped, the consumer sees the end.
pub(crate) struct Outlet {
    /// An `mpsc::Sender` of the items. Only the definition knows their type.
    items: Arc<dyn Any + Send + Sync>,
    /// How many items the consumer has taken. It is closed when the consumer is
    /// gone.
    taken: watch::Receiver<u64>,
    _ends: oneshot::Sender<()>,
}

/// The consumer's end.
pub(crate) struct Inlet<T> {
    items: mpsc::Receiver<T>,
    taken: watch::Sender<u64>,
    ends: oneshot::Receiver<()>,
}

pub(crate) fn channel<T: Send + 'static>(buffer: usize) -> (Outlet, Inlet<T>) {
    let (send, items) = mpsc::channel::<T>(buffer);
    let (taken, takes) = watch::channel(0);
    let (ends, ended) = oneshot::channel();
    let outlet = Outlet {
        items: Arc::new(send),
        taken: takes,
        _ends: ends,
    };
    let inlet = Inlet {
        items,
        taken,
        ends: ended,
    };
    (outlet, inlet)
}

impl Outlet {
    pub(crate) fn is_closed(&self) -> bool {
        self.taken.has_changed().is_err()
    }

    /// Ends when the consumer is gone.
    pub(crate) async fn closed(&self) {
        let mut taken = self.taken.clone();
        while taken.changed().await.is_ok() {}
    }
}

/// How far a step says it has come, and whom to tell once that is written.
pub(crate) struct Mark {
    pub(crate) attempt: u32,
    pub(crate) position: Json,
    pub(crate) written: oneshot::Sender<()>,
}

/// What a stream step gets from its runner.
pub(crate) struct Outflow {
    items: Arc<dyn Any + Send + Sync>,
    taken: watch::Receiver<u64>,
    marks: mpsc::UnboundedSender<Mark>,
    limit_of_values: usize,
    clock: watch::Sender<Clock>,
    /// Why the step cannot go on, whatever it says itself.
    broken: Mutex<Option<&'static str>>,
}

/// The time limits of one stream step.
#[derive(Clone, Copy, Debug)]
struct Clock {
    /// For the whole step.
    ends_at: Instant,
    idle: Option<Idle>,
}

/// The time without an item. It stands still while the step waits for the
/// consumer.
#[derive(Clone, Copy, Debug)]
struct Idle {
    limit: Duration,
    left: Duration,
    since: Instant,
    waiting: u32,
}

impl Clock {
    fn new(limit: Duration, idle: Option<Duration>) -> Self {
        let now = Instant::now();
        Self {
            ends_at: now + limit,
            idle: idle.map(|limit| Idle {
                limit,
                left: limit,
                since: now,
                waiting: 0,
            }),
        }
    }

    /// The next limit, and which one it is.
    fn next(&self) -> (Instant, Cause) {
        let idle = self
            .idle
            .filter(|idle| idle.waiting == 0)
            .map(|idle| idle.since + idle.left);
        match idle {
            Some(at) if at < self.ends_at => (at, Cause::Idle),
            _ => (self.ends_at, Cause::Timeout),
        }
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Outflow {
    pub(crate) fn new(
        outlet: &Outlet,
        marks: mpsc::UnboundedSender<Mark>,
        limit_of_values: usize,
        limit: Duration,
        idle: Option<Duration>,
    ) -> Self {
        Self {
            items: outlet.items.clone(),
            taken: outlet.taken.clone(),
            marks,
            limit_of_values,
            clock: watch::Sender::new(Clock::new(limit, idle)),
            broken: Mutex::default(),
        }
    }

    /// Runs the step within its limits. When a limit is reached at the same
    /// moment as an item, the limit counts.
    pub(crate) async fn within<T>(&self, step: impl Future<Output = T>) -> Result<T, Cause> {
        let mut clock = self.clock.subscribe();
        let mut step = pin!(step);
        loop {
            let (at, cause) = clock.borrow_and_update().next();
            tokio::select! {
                biased;
                () = tokio::time::sleep_until(at) => return Err(cause),
                _ = clock.changed() => {}
                done = &mut step => return Ok(done),
            }
        }
    }

    /// What the step cannot take back by answering something else.
    pub(crate) fn accident(&self) -> Option<Answered> {
        locked(&self.broken).map(|why| Answered::Accident(Cause::Fault, why.to_owned()))
    }

    fn breaks(&self, why: &'static str) -> Disconnected {
        locked(&self.broken).get_or_insert(why);
        Disconnected
    }
}

/// While it is there, the step waits for the consumer.
struct Waiting<'a> {
    clock: &'a watch::Sender<Clock>,
    /// An item was handed over: the time to the next one begins.
    handed: bool,
}

impl<'a> Waiting<'a> {
    /// Waits for ever if a limit is over already: the runner ends the step then.
    async fn begin(clock: &'a watch::Sender<Clock>) -> Self {
        let mut is_over = false;
        clock.send_if_modified(|clock| {
            let now = Instant::now();
            is_over = clock.next().0 <= now;
            if let Some(idle) = clock.idle.as_mut().filter(|_| !is_over) {
                if idle.waiting == 0 {
                    idle.left = idle.left.saturating_sub(now - idle.since);
                }
                idle.waiting += 1;
            }
            !is_over && clock.idle.is_some()
        });
        if is_over {
            std::future::pending::<()>().await;
        }
        Self {
            clock,
            handed: false,
        }
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.clock.send_if_modified(|clock| {
            let Some(idle) = &mut clock.idle else {
                return false;
            };
            idle.waiting -= 1;
            idle.since = Instant::now();
            if self.handed {
                idle.left = idle.limit;
            }
            true
        });
    }
}

/// Where a stream step puts its items. `T` is an item, and `P` a position that
/// it can [`mark`](Self::mark).
pub struct Items<T, P = ()> {
    send: mpsc::Sender<T>,
    flow: Arc<Outflow>,
    attempt: u32,
    sent: Mutex<u64>,
    stop: watch::Receiver<Option<Stop>>,
    types: PhantomData<fn(P)>,
}

impl<T, P> fmt::Debug for Items<T, P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Items")
    }
}

impl<T: Send + 'static, P: Data> Items<T, P> {
    pub(crate) fn new(
        flow: Arc<Outflow>,
        attempt: u32,
        stop: watch::Receiver<Option<Stop>>,
    ) -> Self {
        let send = flow.items.downcast_ref::<mpsc::Sender<T>>();
        Self {
            send: send.expect("the definition made this channel").clone(),
            flow,
            attempt,
            sent: Mutex::default(),
            stop,
            types: PhantomData,
        }
    }

    /// Ends when the execution is cancelled. The end of the process is no
    /// reason to stop before the grace is over.
    async fn cancelled(&self) {
        let mut stop = self.stop.clone();
        let asked = stop.wait_for(|stop| *stop == Some(Stop::Cancel));
        // The runner holds the other end as long as it waits for the step.
        if asked.await.is_err() {
            std::future::pending::<()>().await;
        }
    }

    /// Hands out an item. If the buffer is full, waits for the consumer.
    ///
    /// # Errors
    ///
    /// If nobody takes the items any more, or the execution was cancelled.
    pub async fn send(&self, item: T) -> Result<(), Disconnected> {
        if locked(&self.flow.broken).is_some() {
            return Err(Disconnected);
        }
        let mut waiting = Waiting::begin(&self.flow.clock).await;
        tokio::select! {
            biased;
            () = self.cancelled() => Err(Disconnected),
            room = self.send.reserve() => {
                room.map_err(|_| Disconnected)?.send(item);
                *locked(&self.sent) += 1;
                waiting.handed = true;
                Ok(())
            }
        }
    }

    /// Writes to the journal that the stream has come this far. That happens
    /// after the consumer has taken every item sent before, and this waits for
    /// it. The later steps and the undos of the earlier ones see the last position
    /// at [`Cx::mark`](crate::Cx::mark).
    ///
    /// "Taken" says that it left the buffer, not that it reached a browser.
    /// Every call is a write: mark now and then, not after every item.
    ///
    /// # Errors
    ///
    /// If nobody takes the items any more, or the execution was cancelled. A
    /// position that the consumer has reached is written even then.
    pub async fn mark(&self, position: P) -> Result<(), Disconnected> {
        let position = match answered(Ok(position)) {
            Answered::Ok(position) if position.text().len() <= self.flow.limit_of_values => {
                position
            }
            Answered::Ok(_) => {
                return Err(self.flow.breaks("a position is too large for the journal"));
            }
            _ => {
                return Err(self
                    .flow
                    .breaks("a position cannot be written to the journal and read back"));
            }
        };
        let sent = *locked(&self.sent);
        let _waiting = Waiting::begin(&self.flow.clock).await;
        let mut taken = self.flow.taken.clone();
        if *taken.borrow() < sent {
            let is_taken = tokio::select! {
                biased;
                all = taken.wait_for(|taken| *taken >= sent) => all.is_ok(),
                () = self.cancelled() => false,
            };
            if !is_taken {
                return Err(Disconnected);
            }
        }
        let (written, is_written) = oneshot::channel();
        let mark = Mark {
            attempt: self.attempt,
            position,
            written,
        };
        self.flow.marks.send(mark).map_err(|_| Disconnected)?;
        is_written.await.map_err(|_| Disconnected)
    }
}

/// A stream that runs, seen by its consumer: a [`Stream`] of the items. Whoever
/// drops it before the last item cancels the execution, and the steps before the
/// stream are undone.
pub struct Running<T, O> {
    inlet: Inlet<T>,
    wait: BoxWait<O>,
}

type BoxWait<O> = Pin<Box<dyn Future<Output = Result<Outcome<O>, StoreError>> + Send>>;

impl<T, O> fmt::Debug for Running<T, O> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Running")
    }
}

impl<T, O: Data> Running<T, O> {
    pub(crate) fn new<S: Store>(
        inlet: Inlet<T>,
        client: Client<S>,
        workflow: String,
        id: String,
    ) -> Self {
        Self {
            inlet,
            wait: Box::pin(async move { client.wait_for(&workflow, &id).await }),
        }
    }
}

impl<T, O> Running<T, O> {
    /// The next item. There is none any more when the result of the stream is in
    /// the journal or the execution has ended without one, when
    /// a step before the stream waits for a person, or when this process was
    /// silent for so long that another one has taken the execution over.
    /// [`outcome`](Self::outcome) says why.
    pub async fn next(&mut self) -> Option<T> {
        std::future::poll_fn(|cx| self.poll_item(cx)).await
    }

    fn poll_item(&mut self, cx: &mut Context<'_>) -> Poll<Option<T>> {
        let Inlet { items, taken, ends } = &mut self.inlet;
        if !items.is_closed() && Pin::new(ends).poll(cx).is_ready() {
            // A step may have given its `Items` to somebody who still has them.
            items.close();
        }
        let item = ready!(items.poll_recv(cx));
        if item.is_some() {
            taken.send_modify(|taken| *taken += 1);
        }
        Poll::Ready(item)
    }

    /// Waits for the end and drops the items until then. This does not cancel
    /// the stream.
    ///
    /// # Errors
    ///
    /// If the store cannot be reached or the result is not an `O`.
    pub async fn outcome(mut self) -> Result<Outcome<O>, StoreError> {
        while self.next().await.is_some() {}
        self.wait.await
    }
}

impl<T, O> Unpin for Running<T, O> {}

impl<T, O> Stream for Running<T, O> {
    type Item = T;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<T>> {
        self.poll_item(cx)
    }
}
