//! What `ranvier-http` has to know of runners and stores: whether they are fine, and
//! in which order everything ends.

use crate::client::Client;
use crate::runner::{Handle, Runner};
use crate::store::{Store, StoreError};
use ranvier_http::{Check, CheckError, Server};
use std::collections::HashMap;
use std::fmt;
use std::io;
use std::pin::Pin;
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::JoinSet;

#[cfg(test)]
mod tests;

/// Whether the store answers.
impl<S: Store> Check for Client<S> {
    async fn ready(&self) -> Result<(), CheckError> {
        self.mode().await?;
        Ok(())
    }
}

/// Whether the runner runs, and the store takes its signs of life.
impl<S: Store, A: Send + Sync + 'static> Check for Handle<S, A> {
    async fn ready(&self) -> Result<(), CheckError> {
        let is_alive = self.is_alive();
        is_alive
            .then_some(())
            .ok_or("the runner does not run".into())
    }
}

type Running = Pin<Box<dyn Future<Output = Result<(), ServiceError>> + Send>>;

/// The servers and the runners of a process, which end in the right order.
///
/// 1. Its [`Health`](ranvier_http::Health) is not ready any more, and the servers go on for
///    their [`notice`](Server::notice).
/// 2. They take no more requests and answer those that are under way. The runners go on
///    meanwhile, because a request may wait for an execution.
/// 3. The runners begin nothing more, and finish the steps that are under way.
/// 4. The [last](Self::last) servers end, so that an operator sees all of this.
///
/// It is the same if one of them ends with an error.
///
/// ```no_run
/// # use ranvier::http::{Health, Routes, Server, terminated};
/// # use ranvier::{Client, Flows, MemoryStore, Runner, Service};
/// # async fn serve() -> Result<(), Box<dyn std::error::Error>> {
/// let client = Client::new(MemoryStore::new());
/// let runner = Runner::new(&client, (), Flows::new());
/// let health = Health::new().check("store", client).check("runner", runner.handle());
/// let routes: Routes<()> = Routes::new().nest("/", health.routes());
/// let server = Server::bind(([0, 0, 0, 0], 8080), routes)?.health(&health);
/// Service::new().server(server).runner(runner).run(terminated()).await?;
/// # Ok(())
/// # }
/// ```
#[must_use]
#[derive(Default)]
pub struct Service {
    parts: Vec<Part>,
}

struct Part {
    /// When it has to end: servers first, then runners, then the last servers.
    stage: Stage,
    longest: Duration,
    run: Box<dyn FnOnce(watch::Receiver<Stage>) -> Running + Send>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    #[default]
    Runs,
    Servers,
    Runners,
    Last,
}

/// Which part did not run, and why.
#[derive(Debug)]
#[non_exhaustive]
pub enum ServiceError {
    /// A server.
    Server(io::Error),
    /// A runner.
    Runner(StoreError),
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Server(error) => write!(f, "the server: {error}"),
            Self::Runner(error) => write!(f, "the runner: {error}"),
        }
    }
}

impl std::error::Error for ServiceError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Server(error) => Some(error),
            Self::Runner(error) => Some(error),
        }
    }
}

impl Service {
    /// With nothing in it yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// A server for the clients of the application.
    pub fn server(self, server: Server) -> Self {
        self.serve(Stage::Servers, server)
    }

    /// A server that answers until everything else has ended, such as one for operators.
    pub fn last(self, server: Server) -> Self {
        self.serve(Stage::Last, server)
    }

    fn serve(self, stage: Stage, server: Server) -> Self {
        let longest = server.longest_stop();
        self.part(stage, longest, async move |stop| {
            server.run(stop).await.map_err(ServiceError::Server)
        })
    }

    /// Runs executions.
    pub fn runner<S: Store, A: Send + Sync + 'static>(self, runner: Runner<S, A>) -> Self {
        let longest = runner.longest_stop();
        self.part(Stage::Runners, longest, async move |stop| {
            runner.run(stop).await.map_err(ServiceError::Runner)
        })
    }

    fn part<R>(
        mut self,
        stage: Stage,
        longest: Duration,
        run: impl FnOnce(Pin<Box<dyn Future<Output = ()> + Send>>) -> R + Send + 'static,
    ) -> Self
    where
        R: Future<Output = Result<(), ServiceError>> + Send + 'static,
    {
        let run = move |mut now: watch::Receiver<Stage>| -> Running {
            Box::pin(run(Box::pin(async move {
                _ = now.wait_for(|now| *now >= stage).await;
            })))
        };
        self.parts.push(Part {
            stage,
            longest,
            run: Box::new(run),
        });
        self
    }

    /// The longest time from the moment it is told to stop until it has. Whoever kills
    /// the process has to wait longer: `terminationGracePeriodSeconds` in Kubernetes,
    /// `stop_grace_period` in Compose, `TimeoutStopSec` in systemd.
    pub fn longest_stop(&self) -> Duration {
        let of = |stage| self.parts.iter().filter(move |part| part.stage == stage);
        let longest = |stage| of(stage).map(|part| part.longest).max();
        [Stage::Servers, Stage::Runners, Stage::Last]
            .into_iter()
            .filter_map(longest)
            .sum()
    }

    /// Runs everything until `stop` is ready, such as
    /// [`terminated`](ranvier_http::terminated), or one of them ends.
    ///
    /// # Errors
    ///
    /// The first one that a part ends with. Everything has ended then.
    ///
    /// # Panics
    ///
    /// If a part has panicked, after everything else has ended.
    pub async fn run(self, stop: impl Future<Output = ()> + Send) -> Result<(), ServiceError> {
        tracing::info!(limit = ?self.longest_stop(), "the end can take this long");
        let now = watch::Sender::new(Stage::Runs);
        let mut parts = JoinSet::new();
        let mut left = HashMap::new();
        for Part { stage, run, .. } in self.parts {
            left.insert(parts.spawn(run(now.subscribe())).id(), stage);
        }
        let (mut result, mut panic) = (Ok(()), None);
        let mut stop = std::pin::pin!(stop);
        while !left.is_empty() {
            let is_running = *now.borrow() == Stage::Runs;
            tokio::select! {
                () = &mut stop, if is_running => {}
                Some(ended) = parts.join_next_with_id() => match ended {
                    Ok((part, ended)) => {
                        left.remove(&part);
                        result = result.and(ended);
                    }
                    Err(error) => {
                        left.remove(&error.id());
                        panic = panic.or(error.try_into_panic().ok());
                    }
                },
            }
            // The first of those that are left ends next.
            now.send_replace(left.values().min().copied().unwrap_or(Stage::Last));
        }
        if let Some(panic) = panic {
            std::panic::resume_unwind(panic);
        }
        result
    }
}

impl fmt::Debug for Service {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.parts.iter().map(|part| part.stage))
            .finish()
    }
}
