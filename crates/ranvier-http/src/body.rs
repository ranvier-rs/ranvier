use bytes::Bytes;
use http_body::{Frame, SizeHint};
use http_body_util::BodyExt;
use hyper::body::Incoming;
use std::fmt;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

/// The body of a request or a response.
pub struct Body(Inner);

enum Inner {
    /// Nothing once it was read.
    Whole(Option<Bytes>),
    Incoming(Incoming),
}

/// The body did not come to its end: the client went away, or did not follow
/// the protocol.
#[derive(Debug)]
pub struct BodyError(hyper::Error);

impl fmt::Display for BodyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the body did not come to its end")
    }
}

impl std::error::Error for BodyError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

/// Why a body was not read.
pub(crate) enum Unread {
    TooLarge,
    /// The client went away, or did not follow the protocol.
    Broken,
    /// Nothing came for a long time.
    Slow,
}

/// How long a client may take for the next part of a body, as for the headers.
const NEXT_PART: Duration = Duration::from_secs(30);

impl Body {
    /// A body without a byte.
    pub fn empty() -> Self {
        Self(Inner::Whole(None))
    }

    pub(crate) fn incoming(body: Incoming) -> Self {
        Self(Inner::Incoming(body))
    }

    /// All of it, if it is not larger than `limit`. What is there already is
    /// left out if it was read before.
    pub(crate) async fn read(&mut self, limit: usize) -> Result<Bytes, Unread> {
        let announced = http_body::Body::size_hint(self).lower();
        if usize::try_from(announced).map_or(true, |announced| announced > limit) {
            return Err(Unread::TooLarge);
        }
        let mut parts: Vec<Bytes> = Vec::new();
        let mut length = 0;
        loop {
            let next = tokio::time::timeout(NEXT_PART, self.frame()).await;
            let Some(frame) = next.map_err(|_| Unread::Slow)? else {
                break;
            };
            let Ok(part) = frame.map_err(|_| Unread::Broken)?.into_data() else {
                continue; // Headers after the body.
            };
            length += part.len();
            if length > limit {
                return Err(Unread::TooLarge);
            }
            parts.push(part);
        }
        Ok(match parts.len() {
            0 | 1 => parts.pop().unwrap_or_default(),
            _ => parts.concat().into(),
        })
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
            Inner::Incoming(body) => Pin::new(body).poll_frame(cx).map_err(BodyError),
        }
    }

    fn is_end_stream(&self) -> bool {
        match &self.0 {
            Inner::Whole(bytes) => bytes.as_ref().is_none_or(Bytes::is_empty),
            Inner::Incoming(body) => body.is_end_stream(),
        }
    }

    fn size_hint(&self) -> SizeHint {
        match &self.0 {
            Inner::Whole(bytes) => {
                SizeHint::with_exact(bytes.as_ref().map_or(0, |bytes| bytes.len() as u64))
            }
            Inner::Incoming(body) => body.size_hint(),
        }
    }
}
