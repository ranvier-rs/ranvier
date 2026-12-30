use crate::contract::Contract;
use crate::{Problem, Reply, Response};
use bytes::Bytes;
use http_body::{Frame, SizeHint};
use http_body_util::{BodyExt, LengthLimitError};
use hyper::body::Incoming;
use std::any::Any;
use std::fmt;
use std::pin::Pin;
use std::sync::{Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

/// An error of something borrowed.
pub(crate) type BoxError = Box<dyn std::error::Error + Send + Sync>;
type Boxed = Pin<Box<dyn http_body::Body<Data = Bytes, Error = BodyError> + Send>>;

/// The body of a request or a response.
pub struct Body(Inner);

enum Inner {
    /// Nothing once it was read.
    Whole(Option<Bytes>),
    Incoming(Incoming),
    /// The lock is never waited for: it makes this one `Sync`.
    Other(Mutex<Boxed>),
}

/// Why a body was not read. As a [`Reply`] it is the answer to the client.
#[derive(Debug)]
pub struct BodyError(pub(crate) Why);

#[derive(Debug)]
pub(crate) enum Why {
    TooLarge,
    /// The client went away, or did not follow the protocol.
    Broken(BoxError),
    /// Nothing came for a long time.
    Slow,
    /// It is not a form as the RFC has it.
    NoForm(&'static str),
}

impl Why {
    /// A layer around the body may have packed the reason into an error of its own.
    fn of(error: BoxError) -> Self {
        let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(&*error);
        while let Some(error) = cause {
            match error.downcast_ref::<BodyError>() {
                Some(BodyError(Self::TooLarge)) => return Self::TooLarge,
                _ if error.is::<LengthLimitError>() => return Self::TooLarge,
                _ => cause = error.source(),
            }
        }
        Self::Broken(error)
    }
}

impl fmt::Display for BodyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.0 {
            Why::TooLarge => "the body is too large",
            Why::Broken(_) => "the body did not arrive",
            Why::Slow => "the body took too long",
            Why::NoForm(why) => why,
        })
    }
}

impl std::error::Error for BodyError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.0 {
            Why::Broken(error) => Some(&**error),
            _ => None,
        }
    }
}

impl Reply for BodyError {
    fn describe(contract: &mut Contract) {
        contract.refuses(400, "the body did not arrive");
        contract.refuses(408, "the body took too long");
        contract.refuses(413, "the body is too large");
    }

    fn into_response(self) -> Response {
        Problem::from(self).into_response()
    }
}

/// For a handler that reads a body or [`Parts`](crate::Parts) with `?`.
impl From<BodyError> for Problem {
    fn from(error: BodyError) -> Self {
        let status = match error.0 {
            Why::TooLarge => 413,
            Why::Broken(_) | Why::NoForm(_) => 400,
            Why::Slow => 408,
        };
        Self::new(status, error.to_string())
    }
}

/// How long a client may take for the next part of a body, as for the headers.
pub(crate) const NEXT_PART: Duration = Duration::from_secs(30);

impl Body {
    /// A body without a byte.
    pub fn empty() -> Self {
        Self(Inner::Whole(None))
    }

    /// Any other body, such as one that is made while it is sent.
    pub fn new<B>(body: B) -> Self
    where
        B: http_body::Body<Data = Bytes> + Send + 'static,
        B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
    {
        let mut body = Some(body);
        // One of these is not packed again.
        if let Some(own) = (&mut body as &mut dyn Any).downcast_mut::<Option<Self>>() {
            return own.take().unwrap_or_else(Self::empty);
        }
        let body = body.map(|body| body.map_err(|error| BodyError(Why::of(error.into()))));
        body.map_or_else(Self::empty, |body| {
            Self(Inner::Other(Mutex::new(Box::pin(body))))
        })
    }

    pub(crate) fn incoming(body: Incoming) -> Self {
        Self(Inner::Incoming(body))
    }

    /// All of it that was not read before.
    ///
    /// # Errors
    ///
    /// If it has more bytes than `limit`, breaks off, or nothing comes for 30
    /// seconds.
    pub async fn read(&mut self, limit: usize) -> Result<Bytes, BodyError> {
        let announced = http_body::Body::size_hint(self).lower();
        if usize::try_from(announced).map_or(true, |announced| announced > limit) {
            return Err(BodyError(Why::TooLarge));
        }
        if let Inner::Whole(bytes) = &mut self.0 {
            return Ok(bytes.take().unwrap_or_default());
        }
        let mut parts: Vec<Bytes> = Vec::new();
        let mut length = 0;
        loop {
            let next = tokio::time::timeout(NEXT_PART, self.frame()).await;
            let Some(frame) = next.map_err(|_| BodyError(Why::Slow))? else {
                break;
            };
            let Ok(part) = frame?.into_data() else {
                continue; // Headers after the body.
            };
            length += part.len();
            if length > limit {
                return Err(BodyError(Why::TooLarge));
            }
            parts.push(part);
        }
        Ok(match parts.len() {
            0 | 1 => parts.pop().unwrap_or_default(),
            _ => parts.concat().into(),
        })
    }
}

/// Without a byte. Some layers of `tower` make their own answers of it.
impl Default for Body {
    fn default() -> Self {
        Self::empty()
    }
}

impl<T: Into<Bytes>> From<T> for Body {
    fn from(bytes: T) -> Self {
        Self(Inner::Whole(Some(bytes.into())))
    }
}

impl fmt::Debug for Body {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Body")
    }
}

impl http_body::Body for Body {
    type Data = Bytes;
    type Error = BodyError;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, BodyError>>> {
        match &mut self.get_mut().0 {
            Inner::Whole(bytes) => {
                let bytes = bytes.take().filter(|bytes| !bytes.is_empty());
                Poll::Ready(bytes.map(|bytes| Ok(Frame::data(bytes))))
            }
            Inner::Incoming(body) => {
                let broken = |error: hyper::Error| BodyError(Why::Broken(error.into()));
                Pin::new(body).poll_frame(cx).map_err(broken)
            }
            Inner::Other(body) => {
                let body = body.get_mut().unwrap_or_else(PoisonError::into_inner);
                body.as_mut().poll_frame(cx)
            }
        }
    }

    fn is_end_stream(&self) -> bool {
        match &self.0 {
            Inner::Whole(bytes) => bytes.as_ref().is_none_or(Bytes::is_empty),
            Inner::Incoming(body) => body.is_end_stream(),
            Inner::Other(body) => locked(body).is_end_stream(),
        }
    }

    fn size_hint(&self) -> SizeHint {
        match &self.0 {
            Inner::Whole(bytes) => {
                SizeHint::with_exact(bytes.as_ref().map_or(0, |bytes| bytes.len() as u64))
            }
            Inner::Incoming(body) => body.size_hint(),
            Inner::Other(body) => locked(body).size_hint(),
        }
    }
}

fn locked(body: &Mutex<Boxed>) -> std::sync::MutexGuard<'_, Boxed> {
    body.lock().unwrap_or_else(PoisonError::into_inner)
}
