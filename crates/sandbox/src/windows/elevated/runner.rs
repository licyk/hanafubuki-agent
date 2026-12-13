// The runner's side of the protocol, as Codex's
// `src/bin/command_runner/win.rs` (`main`: read the spawn request, start the
// child, report ready, pump output as frames, forward input frames, report
// the exit) at 57a808a392, Apache-2.0. Modified for hanafubuki-agent: the
// child's streams are anonymous pipes the runner owns, so the MSYS debug
// loop (`msys::wait`) keeps the main thread as before, and the pumps run
// beside it.

use std::fs::File;
use std::io::{Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::mpsc::{self, TryRecvError};
use std::thread;
use std::time::Duration;

use parking_lot::Mutex;
use windows_sys::Win32::Foundation::ERROR_BROKEN_PIPE;
use windows_sys::Win32::System::Pipes::{CreatePipe, PeekNamedPipe};

use super::super::process::Standard;
use super::super::token::last_error;
use super::ipc::{self, Frame, Message, Stream};
use crate::helper::HelperRequest;

/// Serves one spawn request over `(input, output)` and returns the child's
/// exit status. A failure before or during the child is reported as a
/// `Failure` frame and as `Err`.
pub(super) fn serve(mut input: File, output: File) -> Result<u32, String> {
    let Some(frame) = ipc::read(&mut input)? else {
        return Err("the helper closed the pipe before the request".to_string());
    };
    let request = frame.into_request()?;
    let output = Mutex::new(output);
    match run(request, input, &output) {
        Ok(code) => Ok(code),
        Err(error) => {
            let _ = ipc::write(
                &mut *output.lock(),
                &Frame::new(Message::Failure {
                    message: error.clone(),
                }),
            );
            Err(error)
        }
    }
}

fn run(request: HelperRequest, input: File, output: &Mutex<File>) -> Result<u32, String> {
    let (child_input, our_input) = pipe()?;
    let (our_output, child_output) = pipe()?;
    let (our_error, child_error) = pipe()?;
    ipc::write(&mut *output.lock(), &Frame::new(Message::Ready))?;
    let (closed, done) = mpsc::channel::<()>();
    let code = thread::scope(|scope| {
        let pumps = [
            scope.spawn(|| pump_output(our_output, Stream::Stdout, output)),
            scope.spawn(|| pump_output(our_error, Stream::Stderr, output)),
        ];
        let input_pump = scope.spawn(move || pump_input(input, our_input, done));
        let standard = Standard {
            input: Some(child_input),
            output: Some(child_output),
            error: Some(child_error),
        };
        let code = super::super::run_prepared(request, true, standard);
        // The child is gone: its input pipe is closed at the other end, so
        // the input pump would only fail; tell it to stop.
        drop(closed);
        let _ = input_pump.join();
        for pump in pumps {
            let _ = pump.join();
        }
        code
    })?;
    ipc::write(&mut *output.lock(), &Frame::new(Message::Exit { code }))?;
    Ok(code)
}

fn pipe() -> Result<(OwnedHandle, OwnedHandle), String> {
    let mut read = std::ptr::null_mut();
    let mut write = std::ptr::null_mut();
    // SAFETY: the two handles are new and owned below.
    if unsafe { CreatePipe(&mut read, &mut write, std::ptr::null(), 0) } == 0 {
        return Err(last_error("create sandbox stdio pipe"));
    }
    // SAFETY: `CreatePipe` returned two new handles.
    Ok(unsafe {
        (
            OwnedHandle::from_raw_handle(read as _),
            OwnedHandle::from_raw_handle(write as _),
        )
    })
}

/// The child's `stream`, as frames, until it closes its end.
fn pump_output(reader: OwnedHandle, stream: Stream, output: &Mutex<File>) {
    let mut reader = unsafe { File::from_raw_handle(reader.as_raw_handle() as _) };
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = match reader.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        let frame = Frame::new(Message::Output {
            stream,
            data: buffer[..read].to_vec(),
        });
        if ipc::write(&mut *output.lock(), &frame).is_err() {
            break;
        }
    }
}

/// The helper's input frames, as the child's stdin, until the helper closes
/// it or the child is gone (`done` disconnects).
fn pump_input(mut input: File, child: OwnedHandle, done: mpsc::Receiver<()>) {
    let mut child = unsafe { File::from_raw_handle(child.as_raw_handle() as _) };
    loop {
        // A blocking read cannot be interrupted, so poll: the child is gone
        // when its sender drops, and an empty channel only means it runs.
        let mut available = 0u32;
        let peeked = unsafe {
            PeekNamedPipe(
                input.as_raw_handle() as _,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut available,
                std::ptr::null_mut(),
            )
        };
        if peeked == 0
            && std::io::Error::last_os_error().raw_os_error() == Some(ERROR_BROKEN_PIPE as i32)
        {
            return;
        }
        if peeked == 0 || available == 0 {
            if matches!(done.try_recv(), Err(TryRecvError::Disconnected)) {
                return;
            }
            thread::sleep(Duration::from_millis(5));
            continue;
        }
        match ipc::read(&mut input) {
            Ok(Some(frame)) => match frame.message {
                Message::Input { data } => {
                    if child.write_all(&data).is_err() {
                        return;
                    }
                }
                Message::CloseInput => return,
                _ => {}
            },
            Ok(None) | Err(_) => return,
        }
    }
}
