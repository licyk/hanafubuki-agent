//! Where a connection's frames come from and go to. A WebSocket is one of
//! these; so is a pair of channels, for a server in this same process. The
//! protocol above it does not know which.

use std::pin::Pin;

use futures_util::Stream;
use tokio_tungstenite::tungstenite::Message;

/// The carrier's message type, so a host that runs the server in its own
/// process names it without depending on the WebSocket library itself.
pub type CarrierMessage = Message;

/// What a connection reads: the peer's messages, in order.
pub(crate) trait FrameSource: Send {
    fn next(&mut self) -> Pin<Box<dyn std::future::Future<Output = Option<Message>> + Send + '_>>;
}

/// What a connection writes.
pub(crate) trait FrameSink: Send {
    fn send(
        &mut self,
        message: Message,
    ) -> Pin<Box<dyn std::future::Future<Output = bool> + Send + '_>>;
}

/// A WebSocket, split into its two halves.
pub(crate) struct SocketSource<S>(pub(crate) S);

impl<S> FrameSource for SocketSource<S>
where
    S: Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin + Send,
{
    fn next(&mut self) -> Pin<Box<dyn std::future::Future<Output = Option<Message>> + Send + '_>> {
        use futures_util::StreamExt;
        // A socket that fails reads as closed: the read loop says so once.
        Box::pin(async move { self.0.next().await.and_then(Result::ok) })
    }
}

/// A WebSocket's writing half.
pub(crate) struct SocketSink<S>(pub(crate) S);

impl<S> FrameSink for SocketSink<S>
where
    S: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin + Send,
{
    fn send(
        &mut self,
        message: Message,
    ) -> Pin<Box<dyn std::future::Future<Output = bool> + Send + '_>> {
        use futures_util::SinkExt;
        Box::pin(async move { self.0.send(message).await.is_ok() })
    }
}

/// A carrier's frames, as the far side of this process reads them: what the
/// server writes is what this source yields, and what this sink takes is
/// what the server reads.
pub struct ChannelSource(pub(crate) tokio::sync::mpsc::UnboundedReceiver<Message>);

/// A byte stream, as a local socket carries: one message holds whatever one
/// read returned, and the protocol's own decoder finds the frames in it.
pub(crate) struct StreamSource<S>(pub(crate) S);

impl<S> FrameSource for StreamSource<S>
where
    S: tokio::io::AsyncRead + Unpin + Send,
{
    fn next(&mut self) -> Pin<Box<dyn std::future::Future<Output = Option<Message>> + Send + '_>> {
        Box::pin(async move {
            use tokio::io::AsyncReadExt;
            let mut buffer = vec![0u8; 64 * 1024];
            match self.0.read(&mut buffer).await {
                Ok(0) | Err(_) => None,
                Ok(read) => {
                    buffer.truncate(read);
                    Some(Message::Binary(buffer.into()))
                }
            }
        })
    }
}

/// The writing half of the same stream.
pub(crate) struct StreamSink<S>(pub(crate) S);

impl<S> FrameSink for StreamSink<S>
where
    S: tokio::io::AsyncWrite + Unpin + Send,
{
    fn send(
        &mut self,
        message: Message,
    ) -> Pin<Box<dyn std::future::Future<Output = bool> + Send + '_>> {
        Box::pin(async move {
            use tokio::io::AsyncWriteExt;
            let bytes = match message {
                Message::Text(text) => text.as_str().as_bytes().to_vec(),
                Message::Binary(bytes) => bytes.to_vec(),
                _ => return true,
            };
            match self.0.write_all(&bytes).await {
                Ok(()) => self.0.flush().await.is_ok(),
                Err(_) => false,
            }
        })
    }
}

impl FrameSource for ChannelSource {
    fn next(&mut self) -> Pin<Box<dyn std::future::Future<Output = Option<Message>> + Send + '_>> {
        Box::pin(async move { self.0.recv().await })
    }
}
