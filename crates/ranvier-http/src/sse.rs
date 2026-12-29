use crate::contract::{Answer, Content, Contract, TypeSchema};
use crate::{Body, Reply, Response};
use bytes::Bytes;
use http::HeaderValue;
use http::header::{CACHE_CONTROL, CONTENT_TYPE, HeaderName};
use http_body::Frame;
use schemars::JsonSchema;
use serde::Serialize;
use std::fmt;
use std::marker::PhantomData;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::{Instant, Sleep};

/// How long nothing is said. Then a comment is sent, so that nobody on the way takes the
/// connection for dead, and one that is dead is found.
const SILENCE: Duration = Duration::from_secs(15);

type Telling = Pin<Box<dyn Future<Output = ()> + Send>>;

/// Events as they happen, for the `EventSource` of a browser and everything else that reads
/// `text/event-stream`. Each has a `T` as JSON.
///
/// What tells them runs as long as somebody listens. If the client goes away, it is
/// dropped where it waits. If it returns, the answer is at its end: a browser then connects
/// anew, so say with an event of its own that there is nothing more.
///
/// When the server stops, events that have an end go on to it, as long as
/// [`finish_within`](crate::Server::finish_within) lasts. Those that have none have to
/// [end then](Self::until).
///
/// ```
/// use ranvier_http::{Event, Sse, State, Stopping};
/// use schemars::JsonSchema;
/// use serde::Serialize;
/// use tokio::sync::broadcast;
///
/// #[derive(Clone, Serialize, JsonSchema)]
/// struct News { text: String }
///
/// async fn news(State(all): State<broadcast::Sender<News>>, stopping: Stopping) -> Sse<News> {
///     let mut news = all.subscribe();
///     Sse::new(async move |events| {
///         while let Ok(news) = news.recv().await {
///             events.send(Event::new(news)).await;
///         }
///     })
///     .until(stopping)
/// }
/// ```
pub struct Sse<T> {
    telling: Telling,
    told: mpsc::Receiver<Bytes>,
    of: PhantomData<fn() -> T>,
}

/// Where to put the events of an [`Sse`].
pub struct Events<T> {
    tell: mpsc::Sender<Bytes>,
    of: PhantomData<fn(T)>,
}

/// One of the events of an [`Sse`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event<T> {
    data: T,
    name: Option<String>,
    id: Option<String>,
}

impl<T> Event<T> {
    /// With this as its data.
    pub fn new(data: T) -> Self {
        Self {
            data,
            name: None,
            id: None,
        }
    }

    /// Its kind. A browser gives it to the listeners for this name, and one without a name to
    /// `onmessage`.
    ///
    /// # Panics
    ///
    /// If it has a line break.
    #[must_use]
    pub fn name(self, name: impl Into<String>) -> Self {
        let name = Some(one_line(name.into()));
        Self { name, ..self }
    }

    /// A browser that connects anew sends the last one in the header `last-event-id`, and can
    /// be given what came after it.
    ///
    /// # Panics
    ///
    /// If it has a line break.
    #[must_use]
    pub fn id(self, id: impl Into<String>) -> Self {
        let id = Some(one_line(id.into()));
        Self { id, ..self }
    }
}

fn one_line(text: String) -> String {
    let is_one = !text.contains(['\n', '\r', '\0']);
    assert!(is_one, "{text:?} does not fit into a line of an event");
    text
}

impl<T: Serialize> Events<T> {
    /// Sends one, as soon as the client has taken those before it.
    pub async fn send(&self, event: Event<T>) {
        let mut text = String::new();
        for (field, value) in [("event", &event.name), ("id", &event.id)] {
            if let Some(value) = value {
                text += &format!("{field}: {value}\n");
            }
        }
        // JSON has no line breaks of its own.
        match serde_json::to_string(&event.data) {
            Ok(data) => text += &format!("data: {data}\n\n"),
            Err(error) => {
                tracing::error!(%error, "an event cannot be written as JSON and is left out");
                return;
            }
        }
        // If nobody listens any more, this future is gone too.
        _ = self.tell.send(text.into()).await;
    }
}

impl<T> fmt::Debug for Events<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Events")
    }
}

impl<T: Serialize + JsonSchema> Sse<T> {
    /// The events that `tell` sends. It begins when the client is ready for them.
    pub fn new<F, R>(tell: F) -> Self
    where
        F: FnOnce(Events<T>) -> R,
        R: Future<Output = ()> + Send + 'static,
    {
        let (sender, told) = mpsc::channel(1);
        let telling = Box::pin(tell(Events {
            tell: sender,
            of: PhantomData,
        }));
        Self {
            telling,
            told,
            of: PhantomData,
        }
    }

    /// Ends them when the server stops: for those that have no end of their own. Without this
    /// the server waits for them as long as it may, and then cuts them off.
    #[must_use]
    pub fn until(self, stopping: crate::Stopping) -> Self {
        let telling = self.telling;
        Self {
            telling: Box::pin(async move {
                tokio::select! {
                    () = telling => {}
                    () = stopping.begins() => {}
                }
            }),
            ..self
        }
    }
}

impl<T> fmt::Debug for Sse<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Sse")
    }
}

const MEDIA_TYPE: &str = "text/event-stream";

impl<T: Serialize + JsonSchema> Reply for Sse<T> {
    fn describe(contract: &mut Contract) {
        let content = Content::new(MEDIA_TYPE, Some(TypeSchema::written::<T>()));
        contract.answers(Answer::new(200, "events as they happen").content(content));
    }

    fn into_response(self) -> Response {
        let mut response = Response::new(Body::new(Told {
            telling: Some(self.telling),
            told: self.told,
            silence: Box::pin(tokio::time::sleep(SILENCE)),
        }));
        let headers = response.headers_mut();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static(MEDIA_TYPE));
        headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        // nginx would collect them otherwise.
        let buffering = HeaderName::from_static("x-accel-buffering");
        headers.insert(buffering, HeaderValue::from_static("no"));
        response
    }
}

struct Told {
    /// Nothing once it has ended.
    telling: Option<Telling>,
    told: mpsc::Receiver<Bytes>,
    silence: Pin<Box<Sleep>>,
}

impl http_body::Body for Told {
    type Data = Bytes;
    type Error = std::convert::Infallible;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        let this = self.get_mut();
        if let Some(telling) = &mut this.telling
            && telling.as_mut().poll(cx).is_ready()
        {
            this.telling = None;
        }
        let said = match this.told.poll_recv(cx) {
            Poll::Ready(Some(event)) => event,
            // The sender may live on somewhere else, but nobody tells anything more.
            _ if this.telling.is_none() => return Poll::Ready(None),
            _ => match this.silence.as_mut().poll(cx) {
                Poll::Ready(()) => Bytes::from_static(b":\n\n"),
                Poll::Pending => return Poll::Pending,
            },
        };
        this.silence.as_mut().reset(Instant::now() + SILENCE);
        Poll::Ready(Some(Ok(Frame::data(said))))
    }
}
