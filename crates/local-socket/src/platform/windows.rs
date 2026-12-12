// Modified from OpenAI Codex (Apache-2.0).

//! The same socket on Windows, where `uds_windows` represents the rendezvous
//! as a path and access is bounded by a DACL rather than by mode bits.

use std::io;
use std::io::Result as IoResult;
use std::net::Shutdown;
use std::ops::Deref;
use std::os::windows::io::AsRawSocket;
use std::os::windows::io::AsSocket;
use std::os::windows::io::BorrowedSocket;
use std::path::Path;
use std::pin::Pin;
use std::task::ready;
use std::task::Context;
use std::task::Poll;

use async_io::Async;
use tokio::io::AsyncRead;
use tokio::io::AsyncWrite;
use tokio::io::ReadBuf;
use tokio::task;
use tokio_util::compat::Compat;
use tokio_util::compat::FuturesAsyncReadCompatExt;

pub(crate) struct Stream(Compat<Async<WindowsUnixStream>>);

impl Stream {
    pub(crate) fn peer_pid(&self) -> IoResult<u32> {
        crate::windows_peer::peer_pid(self.0.get_ref().get_ref().as_raw_socket())
    }

    pub(crate) fn ensure_non_elevated_peer(&self) -> IoResult<()> {
        crate::windows_peer::ensure_non_elevated_peer(self.0.get_ref().get_ref().as_raw_socket())
    }
}

pub(crate) async fn prepare_private_socket_directory(socket_dir: &Path) -> IoResult<()> {
    let socket_dir = socket_dir.to_path_buf();
    spawn_blocking_io(move || crate::windows_security::prepare_private_directory(&socket_dir)).await
}

pub(crate) struct Listener(Async<WindowsUnixListener>);

pub(crate) async fn bind_listener(socket_path: &Path) -> IoResult<Listener> {
    let socket_path = socket_path.to_path_buf();
    let listener = spawn_blocking_io(move || uds_windows::UnixListener::bind(socket_path)).await?;
    Async::new(WindowsUnixListener::from(listener)).map(Listener)
}

impl Listener {
    pub(crate) async fn accept(&mut self) -> IoResult<Stream> {
        let (stream, _addr) = self.0.read_with(|listener| listener.accept()).await?;
        Async::new(WindowsUnixStream::from(stream))
            .map(FuturesAsyncReadCompatExt::compat)
            .map(Stream)
    }
}

pub(crate) async fn connect_stream(socket_path: &Path) -> IoResult<Stream> {
    let socket_path = socket_path.to_path_buf();
    let stream = spawn_blocking_io(move || uds_windows::UnixStream::connect(socket_path)).await?;
    Async::new(WindowsUnixStream::from(stream))
        .map(FuturesAsyncReadCompatExt::compat)
        .map(Stream)
}

pub(crate) async fn is_stale_socket_path(socket_path: &Path) -> IoResult<bool> {
    tokio::fs::try_exists(socket_path).await
}

async fn spawn_blocking_io<T>(
    operation: impl FnOnce() -> IoResult<T> + Send + 'static,
) -> IoResult<T>
where
    T: Send + 'static,
{
    task::spawn_blocking(operation)
        .await
        .map_err(|err| io::Error::other(format!("blocking socket task failed: {err}")))?
}

pub(crate) struct WindowsUnixListener(uds_windows::UnixListener);

impl From<uds_windows::UnixListener> for WindowsUnixListener {
    fn from(listener: uds_windows::UnixListener) -> Self {
        Self(listener)
    }
}

impl Deref for WindowsUnixListener {
    type Target = uds_windows::UnixListener;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl AsSocket for WindowsUnixListener {
    fn as_socket(&self) -> BorrowedSocket<'_> {
        unsafe { BorrowedSocket::borrow_raw(self.as_raw_socket()) }
    }
}

pub(crate) struct WindowsUnixStream(uds_windows::UnixStream);

impl From<uds_windows::UnixStream> for WindowsUnixStream {
    fn from(stream: uds_windows::UnixStream) -> Self {
        Self(stream)
    }
}

impl Deref for WindowsUnixStream {
    type Target = uds_windows::UnixStream;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl AsSocket for WindowsUnixStream {
    fn as_socket(&self) -> BorrowedSocket<'_> {
        unsafe { BorrowedSocket::borrow_raw(self.as_raw_socket()) }
    }
}

impl io::Read for WindowsUnixStream {
    fn read(&mut self, buf: &mut [u8]) -> IoResult<usize> {
        io::Read::read(&mut self.0, buf)
    }
}

impl io::Write for WindowsUnixStream {
    fn write(&mut self, buf: &[u8]) -> IoResult<usize> {
        io::Write::write(&mut self.0, buf)
    }

    fn flush(&mut self) -> IoResult<()> {
        io::Write::flush(&mut self.0)
    }
}

impl AsyncRead for Stream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<IoResult<()>> {
        Pin::new(&mut self.get_mut().0).poll_read(cx, buf)
    }
}

impl AsyncWrite for Stream {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<IoResult<usize>> {
        Pin::new(&mut self.get_mut().0).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<IoResult<()>> {
        Pin::new(&mut self.get_mut().0).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<IoResult<()>> {
        let stream = &mut self.get_mut().0;
        ready!(Pin::new(&mut *stream).poll_flush(cx))?;
        // `Compat<Async<_>>` maps shutdown to `poll_close()`, which only
        // flushes for `async_io::Async`; call the socket shutdown directly.
        stream.get_ref().get_ref().shutdown(Shutdown::Write)?;
        Poll::Ready(Ok(()))
    }
}

unsafe impl async_io::IoSafe for WindowsUnixListener {}
unsafe impl async_io::IoSafe for WindowsUnixStream {}
