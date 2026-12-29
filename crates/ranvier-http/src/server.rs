use crate::client_ip::{Peer, Proxies};
use crate::patient::{Asked, Patient};
use crate::{Body, Endpoint, Health, Stopping};
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto;
use std::convert::Infallible;
use std::fmt;
use std::io;
use std::net::{SocketAddr, TcpListener};
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{Semaphore, watch};
use tokio::task::JoinSet;

/// Answers requests at an address.
pub struct Server {
    listener: TcpListener,
    address: SocketAddr,
    endpoint: Endpoint,
    finish_within: Duration,
    proxies: Proxies,
    health: Option<Health>,
    notice: Duration,
    connections: usize,
    #[cfg(feature = "tls")]
    tls: Option<crate::Tls>,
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
            health: None,
            notice: Duration::from_secs(5),
            connections: 10_000,
            #[cfg(feature = "tls")]
            tls: None,
        })
    }

    /// The address it has taken.
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// How long the end waits for requests that are under way, and for tasks that hold a
    /// [`Stopping`], 30 seconds if not set. The connections that are left are cut.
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

    /// When the server is told to stop, this is not ready any more, and the server goes on for
    /// the [`notice`](Self::notice) before it takes no more requests. Whatever is in front of
    /// it sends the next ones somewhere else meanwhile.
    #[must_use]
    pub fn health(self, health: &Health) -> Self {
        Self {
            health: Some(health.clone()),
            ..self
        }
    }

    /// How long the machine in front may take to see that this one is not ready, 5 seconds
    /// if not set. It has to ask more often than that. Without
    /// [`health`](Self::health) nobody can see it, and the server does not wait.
    #[must_use]
    pub fn notice(self, limit: Duration) -> Self {
        Self {
            notice: limit,
            ..self
        }
    }

    /// How many connections there can be at the same time, 10,000 if not set. The next ones
    /// wait until one of them ends. The limit that the system has for the files of a process
    /// has to be higher.
    #[must_use]
    pub fn connections(self, limit: usize) -> Self {
        Self {
            connections: limit.max(1),
            ..self
        }
    }

    /// The longest time from the moment it is told to stop until it has. Whoever kills the
    /// process has to wait longer.
    pub fn longest_stop(&self) -> Duration {
        let notice = self.health.as_ref().map_or(Duration::ZERO, |_| self.notice);
        notice + self.finish_within
    }

    /// Speaks HTTPS, and nothing else.
    #[cfg(feature = "tls")]
    #[must_use]
    pub fn tls(self, tls: crate::Tls) -> Self {
        Self {
            tls: Some(tls),
            ..self
        }
    }

    /// Answers requests until `stop` is ready, such as [`terminated`](crate::terminated).
    /// Then it takes no more, and returns when those under way are answered.
    ///
    /// # Errors
    ///
    /// If the system does not let it wait for connections.
    ///
    /// # Panics
    ///
    /// If it is not called in a Tokio runtime with I/O.
    pub async fn run(self, stop: impl Future<Output = ()> + Send) -> io::Result<()> {
        let listener = tokio::net::TcpListener::from_std(self.listener)?;
        let (ends, end) = watch::channel(false);
        let mut connections = JoinSet::new();
        // Aborted when this returns.
        #[cfg(feature = "tls")]
        let _watch = self.tls.clone().map(|tls| {
            let mut watch = JoinSet::new();
            watch.spawn(tls.watch());
            watch
        });
        let stop = async {
            stop.await;
            if let Some(health) = &self.health {
                health.leave();
                tokio::time::sleep(self.notice).await;
            }
        };
        let mut stop = pin!(stop);
        let room = Arc::new(Semaphore::new(self.connections));
        let accept = async || {
            let seat = room.clone().acquire_owned().await.ok();
            let (stream, client) = listener.accept().await?;
            _ = stream.set_nodelay(true);
            Ok::<_, io::Error>((Patient::new(stream, seat), client))
        };
        loop {
            tokio::select! {
                () = &mut stop => break,
                accepted = accept() => match accepted {
                    Ok((stream, client)) => {
                        let connection = Connection {
                            peer: Arc::new(Peer {
                                address: client.ip(),
                                proxies: self.proxies.clone(),
                                stopping: Stopping::new(end.clone()),
                            }),
                            endpoint: self.endpoint.clone(),
                        };
                        #[cfg(feature = "tls")]
                        if let Some(tls) = &self.tls {
                            connections.spawn(connection.with_tls(stream, tls.acceptor()));
                            continue;
                        }
                        connections.spawn(connection.answer(stream));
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
        drop(end);
        let all = async {
            while connections.join_next().await.is_some() {}
            // And whoever holds a `Stopping`.
            ends.closed().await;
        };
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

pub(crate) struct Connection {
    pub(crate) peer: Arc<Peer>,
    pub(crate) endpoint: Endpoint,
}

impl Connection {
    #[cfg(feature = "tls")]
    async fn with_tls(
        self,
        stream: Patient<tokio::net::TcpStream>,
        tls: tokio_rustls::TlsAcceptor,
    ) {
        let stopping = self.peer.stopping.clone();
        tokio::select! {
            shaken = tokio::time::timeout(crate::patient::PATIENCE, tls.accept(stream)) => match shaken {
                Ok(Ok(stream)) => self.answer(stream).await,
                Ok(Err(error)) => tracing::debug!(%error, "a client did not agree on TLS"),
                Err(_) => tracing::debug!("a client took too long to agree on TLS"),
            },
            () = stopping.begins() => {}
        }
    }

    pub(crate) async fn answer(self, stream: impl AsyncRead + AsyncWrite + Unpin + Send + 'static) {
        let Self { peer, endpoint } = self;
        let stopping = peer.stopping.clone();
        let asked = Arc::new(Asked::new());
        let requests = asked.clone();
        let service = service_fn(move |request: http::Request<hyper::body::Incoming>| {
            let endpoint = endpoint.clone();
            let mut request = request.map(Body::incoming);
            request.extensions_mut().insert(peer.clone());
            let one = requests.one();
            async move {
                let answer = endpoint.ask(request).await;
                drop(one);
                Ok::<_, Infallible>(answer)
            }
        });
        let mut builder = auto::Builder::new(TokioExecutor::new());
        // With a timer, a client has 30 seconds to send the headers of every request.
        builder.http1().timer(TokioTimer::new());
        #[cfg(feature = "http2")]
        builder
            .http2()
            .timer(TokioTimer::new())
            .max_concurrent_streams(100)
            // One that is gone without a word is found.
            .keep_alive_interval(crate::patient::PATIENCE);
        let connection = builder.serve_connection_with_upgrades(TokioIo::new(stream), service);
        let mut connection = pin!(connection);
        let mut ends = false;
        let served = loop {
            tokio::select! {
                served = &mut connection => break served,
                () = stopping.begins(), if !ends => {}
                // What is on its way to the client still gets there.
                () = asked.is_over(), if !ends => {}
            }
            ends = true;
            connection.as_mut().graceful_shutdown();
        };
        if let Err(error) = served {
            tracing::debug!(%error, "a connection ended early");
        }
    }
}
