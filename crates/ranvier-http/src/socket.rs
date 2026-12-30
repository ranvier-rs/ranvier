use crate::extract::limit;
use crate::patient::PATIENCE;
use crate::safe::{ELSEWHERE, OwnSite, Site};
use crate::{Answer, Body, Contract, FromRequest, Problem, Reply, Request, Response, Stopping};
use bytes::Bytes;
use futures_util::{SinkExt as _, StreamExt as _};
use http::header::{
    CONNECTION, HeaderName, SEC_WEBSOCKET_ACCEPT, SEC_WEBSOCKET_KEY, SEC_WEBSOCKET_PROTOCOL,
    SEC_WEBSOCKET_VERSION, UPGRADE,
};
use http::{HeaderValue, Method, StatusCode};
use hyper::upgrade::{OnUpgrade, Upgraded};
use hyper_util::rt::TokioIo;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::sync::oneshot;
use tokio::time::{Instant, sleep_until, timeout};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::{Error, Message as Frame};
use tracing::Instrument as _;

type Line = WebSocketStream<TokioIo<Upgraded>>;

/// How long the other side may take to agree that it is over.
const FAREWELL: Duration = Duration::from_secs(5);

/// A request to open a WebSocket: a connection on which both sides say something whenever
/// they want to.
///
/// It is an argument of a handler for `GET`, and [`run`](Self::run) makes the answer. The
/// arguments and policies of the route are what they are elsewhere, so say with them who may
/// open one. They are asked once: a connection goes on when a session has ended.
///
/// A browser lets every page open one, with the cookies of whoever looks at it. So a page of
/// another site gets a 403, unless [`OwnSite`] knows it or
/// [`AnySite`](crate::AnySite) may.
///
/// What is said is not in the contract. If only the server has something to say,
/// [`Sse`](crate::Sse) does that with less, and is in it.
///
/// ```
/// use ranvier_http::{Message, Routes, Switched, WebSocket};
///
/// async fn echo(asked: WebSocket) -> Switched {
///     asked.run(async |mut socket| {
///         while let Some(message) = socket.receive().await {
///             if socket.send(message).await.is_err() {
///                 break;
///             }
///         }
///     })
/// }
///
/// let routes: Routes<()> = Routes::new().get("/echo", echo);
/// ```
pub struct WebSocket {
    connection: OnUpgrade,
    accept: HeaderValue,
    offered: Vec<String>,
    protocol: Option<String>,
    largest: usize,
    stopping: Stopping,
}

/// The answer that a WebSocket is open now, see [`WebSocket::run`].
pub struct Switched(Response);

/// An open WebSocket, see [`WebSocket::run`].
///
/// When it is dropped, the client is told that it is over.
pub struct Socket {
    /// There until it is dropped.
    line: Option<Line>,
    back: Option<oneshot::Sender<(Line, Why)>>,
    why: Why,
    protocol: Option<String>,
    stopping: Stopping,
    /// When the client has last said something, or was asked to.
    since: Instant,
    /// Whether it was asked whether it is still there.
    asked: bool,
    /// Something may not have been sent to its end.
    unsent: bool,
}

/// Why it is over.
#[derive(Clone, Debug)]
enum Why {
    /// Nobody has said why.
    Done,
    /// The application has.
    Said(CloseFrame),
    /// The client has.
    Left,
    /// The client does not follow the rules, or asks too much.
    Broken(CloseCode),
    /// Nobody is there any more.
    Gone,
}

/// Something that is said on a [`Socket`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// Words, and most often JSON.
    Text(String),
    /// Anything else.
    Binary(Bytes),
}

/// The client of a [`Socket`] is not there any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gone;

impl fmt::Display for Gone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the client is not there any more")
    }
}

impl std::error::Error for Gone {}

impl From<String> for Message {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<&str> for Message {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<Bytes> for Message {
    fn from(bytes: Bytes) -> Self {
        Self::Binary(bytes)
    }
}

impl From<Vec<u8>> for Message {
    fn from(bytes: Vec<u8>) -> Self {
        Self::Binary(bytes.into())
    }
}

/// Everything in the headers with this name that a comma separates.
fn listed(request: &Request, name: HeaderName) -> impl Iterator<Item = &str> {
    let values = request.headers().get_all(name).into_iter();
    let values = values.filter_map(|value| value.to_str().ok());
    values.flat_map(|value| value.split(',').map(str::trim))
}

/// Whether it asks for a WebSocket.
pub(crate) fn is_asked(request: &Request) -> bool {
    request.method() == Method::GET
        && listed(request, CONNECTION).any(|it| it.eq_ignore_ascii_case("upgrade"))
        && listed(request, UPGRADE).any(|it| it.eq_ignore_ascii_case("websocket"))
}

const NOT_ONE: &str = "it is only for WebSockets";

impl<S: Send + Sync> FromRequest<S> for WebSocket {
    /// # Panics
    ///
    /// If the route is not for `GET`: every WebSocket begins with that.
    fn describe(contract: &mut Contract) {
        let method = contract.method.as_ref();
        assert!(
            method.is_none_or(|it| it == Method::GET),
            "{} {} takes a WebSocket, which begins with GET",
            method.map_or("", Method::as_str),
            contract.path
        );
        contract.refuses(403, ELSEWHERE);
        contract.refuses(426, NOT_ONE);
    }

    async fn from_request(request: &mut Request, _: &Arc<S>) -> Result<Self, Response> {
        let version = listed(request, SEC_WEBSOCKET_VERSION).any(|it| it == "13");
        let key = request.headers().get(SEC_WEBSOCKET_KEY);
        let (true, true, Some(key)) = (is_asked(request), version, key) else {
            let mut refusal = Problem::new(426, NOT_ONE).into_response();
            let headers = refusal.headers_mut();
            headers.insert(CONNECTION, HeaderValue::from_static("upgrade"));
            headers.insert(UPGRADE, HeaderValue::from_static("websocket"));
            headers.insert(SEC_WEBSOCKET_VERSION, HeaderValue::from_static("13"));
            return Err(refusal);
        };
        let accept = derive_accept_key(key.as_bytes());
        let accept = HeaderValue::try_from(accept);
        let accept = accept.map_err(|_| Problem::new(400, "the key is none").into_response())?;
        let site = request.extensions().get::<Site>().copied();
        let is_own = match site {
            Some(Site(is_own)) => is_own,
            None => OwnSite::only().knows(request).await,
        };
        if !is_own {
            return Err(Problem::new(403, ELSEWHERE).into_response());
        }
        if request.extensions().get::<OnUpgrade>().is_none() {
            tracing::warn!("no server has received this request: there is no connection in it");
        }
        Ok(Self {
            offered: listed(request, SEC_WEBSOCKET_PROTOCOL)
                .map(str::to_owned)
                .collect(),
            protocol: None,
            largest: limit(request),
            stopping: Stopping::take(request, &Arc::new(())).await?,
            accept,
            connection: hyper::upgrade::on(request),
        })
    }
}

impl WebSocket {
    /// Speaks the first of these that the client knows, as in `sec-websocket-protocol`. If it
    /// knows none, there is [none](Socket::protocol).
    #[must_use]
    pub fn protocols(self, known: &[&str]) -> Self {
        let both = known
            .iter()
            .find(|it| self.offered.iter().any(|o| o == *it));
        Self {
            protocol: both.map(|&it| it.to_owned()),
            ..self
        }
    }

    /// Opens it. What `talk` does runs in a task of its own, also when the client has gone:
    /// [`receive`](Socket::receive) says so. If it returns or drops the socket, the
    /// connection is closed.
    ///
    /// The server [waits](crate::Server::finish_within) for it when it stops.
    ///
    /// # Panics
    ///
    /// If it is not called in a Tokio runtime.
    pub fn run<F, R>(self, talk: F) -> Switched
    where
        F: FnOnce(Socket) -> R + Send + 'static,
        R: Future<Output = ()> + Send + 'static,
    {
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
        let headers = response.headers_mut();
        headers.insert(CONNECTION, HeaderValue::from_static("upgrade"));
        headers.insert(UPGRADE, HeaderValue::from_static("websocket"));
        headers.insert(SEC_WEBSOCKET_ACCEPT, self.accept);
        // It was in a header of the request.
        if let Some(Ok(protocol)) = self.protocol.as_ref().map(HeaderValue::try_from) {
            headers.insert(SEC_WEBSOCKET_PROTOCOL, protocol);
        }
        let config = WebSocketConfig::default()
            // It is there for every connection from its beginning.
            .read_buffer_size(4 * 1024)
            .max_message_size(Some(self.largest))
            .max_frame_size(Some(self.largest));
        let (connection, protocol, stopping) = (self.connection, self.protocol, self.stopping);
        let work = async move {
            let line = match connection.await {
                Ok(connection) => TokioIo::new(connection),
                Err(error) => {
                    tracing::debug!(%error, "a WebSocket was not opened");
                    return;
                }
            };
            let line = WebSocketStream::from_raw_socket(line, Role::Server, Some(config)).await;
            let (back, ended) = oneshot::channel();
            let socket = Socket {
                line: Some(line),
                back: Some(back),
                why: Why::Done,
                protocol,
                stopping: stopping.clone(),
                since: Instant::now(),
                asked: false,
                unsent: false,
            };
            let talk = async move { talk(socket).await };
            let talk = tokio::spawn(talk.in_current_span());
            let ended = tokio::select! {
                // Also if it has given the socket to somebody else.
                ended = ended => ended,
                () = stopping.is_over() => return talk.abort(),
            };
            let Ok((line, why)) = ended else {
                return;
            };
            let code = if stopping.has_begun() {
                CloseCode::Away
            } else {
                CloseCode::Normal
            };
            _ = timeout(FAREWELL, close(line, why, code)).await;
            _ = talk.await;
        };
        tokio::spawn(work.in_current_span());
        Switched(response)
    }
}

/// Tells the client that it is over, and waits until it knows.
async fn close(mut line: Line, why: Why, code: CloseCode) {
    let is_broken = matches!(why, Why::Broken(_));
    let (code, reason) = match why {
        Why::Gone => return,
        Why::Done => (code, Default::default()),
        Why::Said(frame) => (frame.code, frame.reason),
        Why::Broken(code) => (code, Default::default()),
        // The answer to its farewell is written already.
        Why::Left => return drop(line.flush().await),
    };
    if line.close(Some(CloseFrame { code, reason })).await.is_err() {
        return;
    }
    while let Some(Ok(_)) = line.next().await {}
    if is_broken {
        // What it still sends is not understood, but has to be read: the system would take
        // back the farewell otherwise.
        let connection = line.get_mut();
        _ = connection.shutdown().await;
        let mut rest = [0; 1024];
        while let Ok(1..) = connection.read(&mut rest).await {}
    }
}

impl Socket {
    /// The next message. Nothing if there will be none: the client has gone, or the server
    /// stops. In the second case, what you [send](Self::send) now still gets there.
    ///
    /// Always be in here or on the way back: it is also what answers when the client asks
    /// whether somebody is there, and what finds out that the client is not. One that says
    /// nothing for 30 seconds is asked. After 30 more it is gone, also if it is in the middle
    /// of a message.
    ///
    /// Nothing is lost if this is dropped where it waits, as in `tokio::select!`:
    ///
    /// ```
    /// use ranvier_http::Socket;
    /// use tokio::sync::broadcast;
    ///
    /// async fn talk(mut socket: Socket, all: broadcast::Sender<String>) {
    ///     let mut others = all.subscribe();
    ///     loop {
    ///         tokio::select! {
    ///             message = socket.receive() => match message {
    ///                 Some(ranvier_http::Message::Text(text)) => _ = all.send(text),
    ///                 Some(_) => {}
    ///                 None => return,
    ///             },
    ///             Ok(text) = others.recv() => { _ = socket.send(text).await; }
    ///         }
    ///     }
    /// }
    /// ```
    pub async fn receive(&mut self) -> Option<Message> {
        let stopping = self.stopping.clone();
        let line = self.line.as_mut()?;
        loop {
            if !matches!(self.why, Why::Done) || stopping.has_begun() {
                return None;
            }
            if self.unsent {
                if line.flush().await.is_err() {
                    self.why = Why::Gone;
                }
                self.unsent = false;
                continue;
            }
            tokio::select! {
                // What has come counts before the time that has passed.
                biased;
                () = stopping.begins() => {}
                came = line.next() => {
                    (self.since, self.asked) = (Instant::now(), false);
                    match came {
                        Some(Ok(Frame::Text(text))) => {
                            return Some(Message::Text(text.as_str().to_owned()));
                        }
                        Some(Ok(Frame::Binary(bytes))) => return Some(Message::Binary(bytes)),
                        Some(Ok(Frame::Close(_))) => self.why = Why::Left,
                        Some(Ok(_)) => {}
                        Some(Err(error)) => self.why = Why::of(&error),
                        None => self.why = Why::Gone,
                    }
                }
                () = sleep_until(self.since + PATIENCE) => {
                    if self.asked || line.feed(Frame::Ping(Bytes::new())).await.is_err() {
                        tracing::debug!("the client of a WebSocket is not there any more");
                        self.why = Why::Gone;
                    }
                    (self.since, self.asked, self.unsent) = (Instant::now(), true, true);
                }
            }
        }
    }

    /// Says something, as soon as the client has taken what came before it. If this is
    /// dropped where it waits, the client gets the message whole or not at all.
    ///
    /// # Errors
    ///
    /// If the client is not there any more.
    pub async fn send(&mut self, message: impl Into<Message>) -> Result<(), Gone> {
        let message = match message.into() {
            Message::Text(text) => Frame::text(text),
            Message::Binary(bytes) => Frame::Binary(bytes),
        };
        let (Why::Done, Some(line)) = (&self.why, &mut self.line) else {
            return Err(Gone);
        };
        self.unsent = true;
        if let Err(error) = line.send(message).await {
            tracing::debug!(%error, "the client of a WebSocket is not there any more");
            self.why = Why::Gone;
            return Err(Gone);
        }
        self.unsent = false;
        Ok(())
    }

    /// What is spoken, see [`WebSocket::protocols`].
    pub fn protocol(&self) -> Option<&str> {
        self.protocol.as_deref()
    }

    /// Says why it is over: a code from 4000 to 4999 that the client knows, and a few words.
    /// Without this it is 1000, which is nothing special, or 1001 if the server stops.
    ///
    /// Words that do not fit into 123 bytes are cut off.
    ///
    /// # Panics
    ///
    /// If the code is none that can be sent, such as 1006.
    pub fn close(mut self, code: u16, reason: &str) {
        let code = CloseCode::from(code);
        assert!(code.is_allowed(), "a WebSocket cannot end with {code}");
        if let Why::Done = self.why {
            let reason = &reason[..reason.floor_char_boundary(123)];
            let reason = reason.to_owned().into();
            self.why = Why::Said(CloseFrame { code, reason });
        }
    }
}

impl Why {
    fn of(error: &Error) -> Self {
        tracing::debug!(%error, "a WebSocket broke");
        match error {
            Error::Capacity(_) => Self::Broken(CloseCode::Size),
            Error::Utf8(_) => Self::Broken(CloseCode::Invalid),
            Error::Protocol(_) => Self::Broken(CloseCode::Protocol),
            _ => Self::Gone,
        }
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        if let (Some(line), Some(back)) = (self.line.take(), self.back.take()) {
            if std::thread::panicking() {
                self.why = Why::Broken(CloseCode::Error);
            }
            _ = back.send((line, self.why.clone()));
        }
    }
}

impl fmt::Debug for WebSocket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("WebSocket")
    }
}

impl fmt::Debug for Switched {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Switched")
    }
}

impl fmt::Debug for Socket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Socket")
    }
}

impl Reply for Switched {
    fn describe(contract: &mut Contract) {
        contract.answers(Answer::new(101, "a WebSocket is open"));
    }

    fn into_response(self) -> Response {
        self.0
    }
}
