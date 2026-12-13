// The protocol between the helper and its runner, as Codex's
// `ipc_framed.rs` and `framed_io.rs`: length-prefixed JSON frames over the
// two pipes the helper creates for the runner. The runner's command line
// names only the pipes, since `CreateProcessWithLogonW` hands the command
// line to the Secondary Logon service, which caps it at 1024 characters.

use std::io::{Read, Write};

use crate::helper::HelperRequest;

pub(super) const PROTOCOL_VERSION: u8 = 1;
/// A frame is a request, a line of output or a chunk of input, never a
/// stream; a larger one is a broken peer.
const MAX_FRAME_LEN: usize = 8 * 1024 * 1024;

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Frame {
    pub version: u8,
    #[serde(flatten)]
    pub message: Message,
}

/// Helper to runner: `Spawn`, `Input`, `CloseInput`, `Terminate`.
/// Runner to helper: `Ready`, `Output`, `Exit`, `Failure`.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Message {
    Spawn {
        /// [`HelperRequest`] as its own argument vector, which its parser
        /// reads back exactly.
        args: Vec<String>,
    },
    Ready,
    Output {
        stream: Stream,
        data: Vec<u8>,
    },
    Input {
        data: Vec<u8>,
    },
    CloseInput,
    Exit {
        code: u32,
    },
    Failure {
        message: String,
    },
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Stream {
    Stdout,
    Stderr,
}

impl Frame {
    pub fn new(message: Message) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            message,
        }
    }

    pub fn spawn(request: &HelperRequest) -> Result<Self, String> {
        Ok(Self::new(Message::Spawn {
            args: request.to_args().ok_or("sandbox arguments must be UTF-8")?,
        }))
    }

    pub fn into_request(self) -> Result<HelperRequest, String> {
        match self.message {
            Message::Spawn { args } => {
                HelperRequest::parse(args.into_iter().map(Into::into).collect())
            }
            _ => Err("the helper did not send a spawn request".to_string()),
        }
    }
}

pub(super) fn write<W: Write>(writer: &mut W, frame: &Frame) -> Result<(), String> {
    let payload = serde_json::to_vec(frame).map_err(|e| format!("encode frame: {e}"))?;
    writer
        .write_all(&(payload.len() as u32).to_le_bytes())
        .and_then(|()| writer.write_all(&payload))
        .and_then(|()| writer.flush())
        .map_err(|e| format!("write frame: {e}"))
}

pub(super) fn read<R: Read>(reader: &mut R) -> Result<Option<Frame>, String> {
    let mut len = [0u8; 4];
    match reader.read_exact(&mut len) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(format!("read frame: {e}")),
    }
    let len = u32::from_le_bytes(len) as usize;
    if len > MAX_FRAME_LEN {
        return Err(format!("frame too large: {len}"));
    }
    let mut payload = vec![0u8; len];
    reader
        .read_exact(&mut payload)
        .map_err(|e| format!("read frame: {e}"))?;
    let frame: Frame =
        serde_json::from_slice(&payload).map_err(|e| format!("decode frame: {e}"))?;
    if frame.version != PROTOCOL_VERSION {
        return Err(format!(
            "frame version {} is not {PROTOCOL_VERSION}",
            frame.version
        ));
    }
    Ok(Some(frame))
}
