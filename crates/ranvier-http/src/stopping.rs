use crate::{Contract, FromRequest, Request, Response};
use std::fmt;
use std::sync::Arc;
use tokio::sync::watch;

/// Says when the server stops, for whatever would go on without an end: news that are
/// sent as they come, a connection of its own, or a handler that waits for a person.
///
/// It is an argument of a handler. The server waits for whoever holds one, also a task that
/// a handler has started, as long as for a request that is
/// [under way](crate::Server::finish_within).
///
/// ```
/// use ranvier_http::{Problem, Stopping};
///
/// async fn next_order(stopping: Stopping) -> Result<String, Problem> {
///     # async fn order() -> String { "ann".to_owned() }
///     tokio::select! {
///         order = order() => Ok(order),
///         () = stopping.begins() => Err(Problem::new(503, "ask again: another server answers")),
///     }
/// }
/// ```
#[derive(Clone, Default)]
pub struct Stopping(Option<watch::Receiver<bool>>);

impl Stopping {
    pub(crate) fn new(ends: watch::Receiver<bool>) -> Self {
        Self(Some(ends))
    }

    /// Waits until the server takes no more requests. For a request that no server has
    /// received, that is never.
    pub async fn begins(&self) {
        let Some(ends) = &self.0 else {
            return std::future::pending().await;
        };
        // If the server is gone, it has stopped too.
        _ = ends.clone().wait_for(|ends| *ends).await;
    }

    /// Whether it is so far.
    pub fn has_begun(&self) -> bool {
        self.0.as_ref().is_some_and(|ends| *ends.borrow())
    }

    /// Waits until the server has returned, also if it did not want to wait any more.
    #[cfg(feature = "websocket")]
    pub(crate) async fn is_over(&self) {
        let Some(mut ends) = self.0.clone() else {
            return std::future::pending().await;
        };
        while ends.changed().await.is_ok() {}
    }
}

impl fmt::Debug for Stopping {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Stopping").field(&self.has_begun()).finish()
    }
}

impl<S: Send + Sync> FromRequest<S> for Stopping {
    fn describe(_: &mut Contract) {}

    async fn from_request(request: &mut Request, _: &Arc<S>) -> Result<Self, Response> {
        let peer = request.extensions().get::<Arc<crate::client_ip::Peer>>();
        Ok(peer.map(|peer| peer.stopping.clone()).unwrap_or_default())
    }
}

/// Waits until somebody wants the process to end: Ctrl-C, or the signal `SIGTERM`, which
/// is what systemd, Docker and Kubernetes send.
///
/// ```no_run
/// # async fn serve(server: ranvier_http::Server) -> std::io::Result<()> {
/// server.run(ranvier_http::terminated()).await
/// # }
/// ```
pub async fn terminated() {
    let interrupted = async {
        if let Err(error) = tokio::signal::ctrl_c().await {
            tracing::error!(%error, "Ctrl-C is not heard");
            std::future::pending::<()>().await;
        }
    };
    #[cfg(unix)]
    let terminated = async {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut signal) => _ = signal.recv().await,
            Err(error) => {
                tracing::error!(%error, "SIGTERM is not heard");
                std::future::pending::<()>().await;
            }
        }
    };
    #[cfg(not(unix))]
    let terminated = std::future::pending::<()>();
    tokio::select! {
        () = interrupted => {}
        () = terminated => {}
    }
}
