// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The end of a connection whose peer stopped reading.
//!
//! The listener serves a bounded number of connections at once, and a response is written as
//! fast as its peer reads it: a peer that stops reading kept its place for as long as it liked,
//! and enough of them kept every place. [`WriteStall`] ends a connection whose response made no
//! progress for a given time. Only a write that waits counts: a connection with nothing to write
//! (an event stream between two events, a request being answered) is never ended here.
//!
//! Progress is what this side sees of the peer: a write the kernel takes. The kernel holds a part
//! of the response for a peer that reads slowly and makes room again only once a good part of it
//! is gone, a megabyte or so, which a peer at 50 KB/s takes near half a minute to read. The time
//! given is therefore long ([`SILENT`]): it tells a peer that stopped from one that is slow, not
//! a fast one from a slow one.

use std::io::{self, IoSlice};
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::Sleep;

/// How long a response waits on a caller that takes nothing: far past the half minute a caller at
/// 50 KB/s takes to make room, and the end of one that stopped.
pub(super) const SILENT: Duration = Duration::from_secs(120);

/// A stream whose writes fail with [`io::ErrorKind::TimedOut`] once one waited `within` with no
/// byte taken.
#[derive(Debug)]
pub(super) struct WriteStall<S> {
    stream: S,
    within: Duration,
    /// Since when the write in flight waits: set by the first one that finds no room, and
    /// cleared by the next one that is taken.
    waiting: Option<Pin<Box<Sleep>>>,
}

impl<S> WriteStall<S> {
    pub(super) fn new(stream: S, within: Duration) -> Self {
        Self {
            stream,
            within,
            waiting: None,
        }
    }

    /// `written` as the stream gave it, or the end of the connection when it waited too long.
    fn or_stalled(
        &mut self,
        written: Poll<io::Result<usize>>,
        cx: &mut Context<'_>,
    ) -> Poll<io::Result<usize>> {
        if written.is_ready() {
            self.waiting = None;
            return written;
        }
        let within = self.within;
        let waiting = self
            .waiting
            .get_or_insert_with(|| Box::pin(tokio::time::sleep(within)));
        waiting
            .as_mut()
            .poll(cx)
            .map(|()| Err(io::ErrorKind::TimedOut.into()))
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for WriteStall<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for WriteStall<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let written = Pin::new(&mut self.stream).poll_write(cx, buf);
        self.or_stalled(written, cx)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let written = Pin::new(&mut self.stream).poll_write_vectored(cx, bufs);
        self.or_stalled(written, cx)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use std::time::Instant;

    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    use super::*;

    /// A write no peer reads fails as timed out, after the time it was given and not before.
    #[tokio::test]
    async fn a_write_nobody_reads_ends_at_its_time() {
        let (stream, _peer) = tokio::io::duplex(64);
        let mut stream = WriteStall::new(stream, Duration::from_millis(200));
        let asked = Instant::now();
        let error = stream
            .write_all(&[0; 4096])
            .await
            .expect_err("nobody reads it");
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(asked.elapsed() >= Duration::from_millis(200));
    }

    /// A peer that reads slowly is answered whole, however long the whole takes; and a stream
    /// that waits with nothing to write is not ended.
    #[tokio::test]
    async fn a_slow_reader_and_an_idle_stream_are_not_ended() {
        let within = Duration::from_millis(500);
        let (stream, mut peer) = tokio::io::duplex(64);
        let mut stream = WriteStall::new(stream, within);
        let reading = tokio::spawn(async move {
            let mut taken = Vec::new();
            let mut chunk = [0; 64];
            loop {
                tokio::time::sleep(Duration::from_millis(100)).await;
                match peer.read(&mut chunk).await.expect("the peer reads") {
                    0 => return taken,
                    read => taken.extend_from_slice(&chunk[..read]),
                }
            }
        });
        let asked = Instant::now();
        stream
            .write_all(&[7; 640])
            .await
            .expect("each byte in time");
        assert!(
            asked.elapsed() > within,
            "the whole took longer than a stall"
        );
        tokio::time::sleep(within * 2).await;
        stream
            .write_all(b"later")
            .await
            .expect("an idle stream lives");
        drop(stream);
        let taken = reading.await.expect("the peer ends");
        assert_eq!(taken.len(), 645);
        assert!(taken.ends_with(b"later"));
    }
}
