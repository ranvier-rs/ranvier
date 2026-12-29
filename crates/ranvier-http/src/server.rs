use crate::client_ip::{Peer, Proxies};
use crate::{Body, Endpoint};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use std::convert::Infallible;
use std::fmt;
use std::io;
use std::net::{SocketAddr, TcpListener};
use std::pin::pin;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::watch;
use tokio::task::JoinSet;

/// Answers requests at an address.
pub struct Server {
    listener: TcpListener,
    address: SocketAddr,
    endpoint: Endpoint,
    finish_within: Duration,
    proxies: Proxies,
}

impl fmt::Debug for Server {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Server({})", self.address)
    }
}

impl Server {
    /// Takes the address. Clients can connect from now on; they are answered
    /// once the server [runs](Self::run). With the port 0 the system chooses
    /// one, see [`address`](Self::address).
    ///
    /// # Errors
    ///
    /// If the address cannot be used, for example because it is in use.
    pub fn bind(address: impl Into<SocketAddr>, endpoint: impl Into<Endpoint>) -> io::Result<Self> {
        let listener = TcpListener::bind(address.into())?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            address: listener.local_addr()?,
            listener,
            endpoint: endpoint.into(),
            finish_within: Duration::from_secs(30),
            proxies: Proxies::default(),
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

    /// Whose word counts for where a request comes from, see
    /// [`ClientIp`](crate::ClientIp): the addresses of your own proxies, alone or as a
    /// range like `10.0.0.0/8`. Nobody's, if not set.
    ///
    /// # Errors
    ///
    /// If one of them is no address.
    pub fn trust_proxies<P: AsRef<str>>(
        self,
        proxies: impl IntoIterator<Item = P>,
    ) -> io::Result<Self> {
        Ok(Self {
            proxies: Proxies::read(proxies)?,
            ..self
        })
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
                    Ok((stream, client)) => {
                        let peer = Peer {
                            address: client.ip(),
                            proxies: self.proxies.clone(),
                        };
                        let endpoint = self.endpoint.clone();
                        connections.spawn(serve(stream, peer, endpoint, end.clone()));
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

async fn serve(stream: TcpStream, peer: Peer, endpoint: Endpoint, mut end: watch::Receiver<bool>) {
    _ = stream.set_nodelay(true);
    let service = service_fn(move |request: http::Request<hyper::body::Incoming>| {
        let endpoint = endpoint.clone();
        let mut request = request.map(Body::incoming);
        request.extensions_mut().insert(peer.clone());
        async move { Ok::<_, Infallible>(endpoint.ask(request).await) }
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
