use crate::{Body, Routes};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use std::convert::Infallible;
use std::fmt;
use std::io;
use std::net::{SocketAddr, TcpListener};
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::watch;
use tokio::task::JoinSet;

/// Serves routes at an address.
pub struct Server<S> {
    listener: TcpListener,
    address: SocketAddr,
    app: Arc<(Routes<S>, Arc<S>)>,
    finish_within: Duration,
}

impl<S> fmt::Debug for Server<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Server({})", self.address)
    }
}

impl<S: Send + Sync + 'static> Server<S> {
    /// Takes the address. Clients can connect from now on; they are answered
    /// once the server [runs](Self::run). With the port 0 the system chooses
    /// one, see [`address`](Self::address).
    ///
    /// # Errors
    ///
    /// If the address cannot be used, for example because it is in use.
    pub fn bind(
        address: impl Into<SocketAddr>,
        routes: Routes<S>,
        state: Arc<S>,
    ) -> io::Result<Self> {
        let listener = TcpListener::bind(address.into())?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            address: listener.local_addr()?,
            listener,
            app: Arc::new((routes, state)),
            finish_within: Duration::from_secs(30),
        })
    }

    /// The address it has taken.
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// How long the end waits for requests that are under way, 30 seconds if
    /// not set. The connections that are left are cut.
    #[must_use]
    pub fn finish_within(self, limit: Duration) -> Self {
        Self {
            finish_within: limit,
            ..self
        }
    }

    /// Answers requests until `stop` is ready. Then it takes no more, and
    /// returns when those under way are answered.
    ///
    /// # Errors
    ///
    /// If it is not called in a Tokio runtime with I/O.
    pub async fn run(self, stop: impl Future<Output = ()> + Send) -> io::Result<()> {
        let listener = tokio::net::TcpListener::from_std(self.listener)?;
        let (ends, end) = watch::channel(false);
        let mut connections = JoinSet::new();
        let mut stop = pin!(stop);
        loop {
            tokio::select! {
                () = &mut stop => break,
                accepted = listener.accept() => match accepted {
                    Ok((stream, _)) => {
                        connections.spawn(serve(stream, self.app.clone(), end.clone()));
                    }
                    Err(error) => {
                        tracing::warn!(%error, "a connection was not accepted");
                        // It may be that there are too many: some have to end.
                        if !is_of_the_client(&error) {
                            tokio::time::sleep(Duration::from_secs(1)).await;
                        }
                    }
                },
                Some(_) = connections.join_next() => {}
            }
        }
        drop(listener);
        ends.send_replace(true);
        let all = async { while connections.join_next().await.is_some() {} };
        if tokio::time::timeout(self.finish_within, all).await.is_err() {
            tracing::warn!("requests that took too long were cut off");
        }
        Ok(())
    }
}

/// Whether it says something about one connection only.
fn is_of_the_client(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionRefused
            | io::ErrorKind::ConnectionReset
    )
}

async fn serve<S: Send + Sync + 'static>(
    stream: TcpStream,
    app: Arc<(Routes<S>, Arc<S>)>,
    mut end: watch::Receiver<bool>,
) {
    _ = stream.set_nodelay(true);
    let service = service_fn(move |request: http::Request<hyper::body::Incoming>| {
        let app = app.clone();
        async move {
            let (routes, state) = &*app;
            Ok::<_, Infallible>(routes.answer(request.map(Body::incoming), state).await)
        }
    });
    // With a timer, a client has 30 seconds to send its headers.
    let connection = http1::Builder::new()
        .timer(TokioTimer::new())
        .serve_connection(TokioIo::new(stream), service);
    let mut connection = pin!(connection);
    let mut ends = false;
    let served = loop {
        tokio::select! {
            served = &mut connection => break served,
            _ = end.wait_for(|ends| *ends), if !ends => {
                ends = true;
                connection.as_mut().graceful_shutdown();
            }
        }
    };
    if let Err(error) = served {
        tracing::debug!(%error, "a connection ended early");
    }
}
