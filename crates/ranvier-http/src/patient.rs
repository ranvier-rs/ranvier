//! What a client cannot do to a server: keep a connection that it does not use.

use std::io;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, ready};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::OwnedSemaphorePermit;
use tokio::time::{Instant, Sleep, sleep, sleep_until};

/// How long a client may do nothing with a connection: neither ask for something, nor
/// take what it has asked for.
pub(crate) const PATIENCE: Duration = Duration::from_secs(30);

/// The requests of a connection.
pub(crate) struct Asked(Mutex<(usize, Instant)>);

impl Asked {
    pub(crate) fn new() -> Self {
        Self(Mutex::new((0, Instant::now())))
    }

    fn change(&self, by: isize) {
        let mut now = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        *now = (now.0.saturating_add_signed(by), Instant::now());
    }

    /// Until this is dropped there is one more that has no answer yet.
    pub(crate) fn one(self: &Arc<Self>) -> Answering {
        self.change(1);
        Answering(self.clone())
    }

    /// Waits until nothing was asked for so long. An answer that is still being sent does
    /// not count.
    pub(crate) async fn is_over(&self) {
        loop {
            let (open, since) = *self.0.lock().unwrap_or_else(PoisonError::into_inner);
            let end = since + PATIENCE;
            match open {
                0 if end <= Instant::now() => return,
                0 => sleep_until(end).await,
                _ => sleep(PATIENCE).await,
            }
        }
    }
}

pub(crate) struct Answering(Arc<Asked>);

impl Drop for Answering {
    fn drop(&mut self) {
        self.0.change(-1);
    }
}

/// A connection that breaks if the client takes nothing for so long.
pub(crate) struct Patient<I> {
    io: I,
    waits: Option<Pin<Box<Sleep>>>,
    /// Its place among the connections, also if it is not one of HTTP any more.
    _seat: Option<OwnedSemaphorePermit>,
}

impl<I: AsyncWrite + Unpin> Patient<I> {
    pub(crate) fn new(io: I, seat: Option<OwnedSemaphorePermit>) -> Self {
        Self {
            io,
            waits: None,
            _seat: seat,
        }
    }

    fn within<T>(
        &mut self,
        cx: &mut Context<'_>,
        write: impl FnOnce(Pin<&mut I>, &mut Context<'_>) -> Poll<io::Result<T>>,
    ) -> Poll<io::Result<T>> {
        if let Poll::Ready(done) = write(Pin::new(&mut self.io), cx) {
            self.waits = None;
            return Poll::Ready(done);
        }
        let waits = self.waits.get_or_insert_with(|| Box::pin(sleep(PATIENCE)));
        ready!(waits.as_mut().poll(cx));
        Poll::Ready(Err(io::ErrorKind::TimedOut.into()))
    }
}

impl<I: AsyncRead + Unpin> AsyncRead for Patient<I> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().io).poll_read(cx, buffer)
    }
}

impl<I: AsyncWrite + Unpin> AsyncWrite for Patient<I> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.get_mut().within(cx, |io, cx| io.poll_write(cx, bytes))
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        parts: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        self.get_mut()
            .within(cx, |io, cx| io.poll_write_vectored(cx, parts))
    }

    fn is_write_vectored(&self) -> bool {
        self.io.is_write_vectored()
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.get_mut().within(cx, |io, cx| io.poll_flush(cx))
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.get_mut().within(cx, |io, cx| io.poll_shutdown(cx))
    }
}
